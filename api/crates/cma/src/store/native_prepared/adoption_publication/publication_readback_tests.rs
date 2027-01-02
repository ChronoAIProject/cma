use super::*;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::Bson;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_publication_refuses_unbound_receipts_before_database_access() {
    let fixture = executed().await;
    let attempt = observed(&fixture.database).await;

    let mut wrong_kind = fixture.operation.clone();
    wrong_kind.lease.op_kind = MajorOpKind::ProvisionSandbox;
    let mut wrong_fence = fixture.receipt();
    wrong_fence.resources.authority_fence = 0;
    let mut wrong_key = fixture.receipt();
    wrong_key.resources.receipt.rt_op_id = "unrelated-receipt".into();

    for (operation, receipt) in [
        (&wrong_kind, fixture.receipt()),
        (&fixture.operation, wrong_fence),
        (&fixture.operation, wrong_key),
    ] {
        let result = constructed(|| {
            attempt
                .store
                .commit_prepared_create(operation, &fixture.custody, receipt, &fixture.at)
        })
        .await;
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        assert!(attempt.sent.lock().unwrap().is_empty());
    }

    assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Applied(())));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_rollback_refuses_the_wrong_kind_or_phase_before_database_access() {
    let fixture = executed().await;
    let observer = observed(&fixture.database).await;
    let mut wrong_kind = fixture.operation.clone();
    wrong_kind.lease.op_kind = MajorOpKind::ProvisionSandbox;
    wrong_kind.lease.phase = OpExecPhase::FencingRollback;

    for request in [&fixture.operation, &wrong_kind] {
        assert!(matches!(
            constructed(|| observer.store.read_prepared_rollback(request)).await,
            Err(SandboxStoreError::Conflict)
        ));
        assert!(observer.sent.lock().unwrap().is_empty());
    }
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn stale_publication_custody_reports_malformed_lease_and_terminal_result() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let sandboxes = &fixture.store.sandboxes;
    sandboxes
        .update_one(
            doc! {"_id": id},
            doc! {"$set": {"op_lease.lease_until_ms": now_ms() - 1_000}},
        )
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    let aged = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    let lease = aged.get_document("op_lease").unwrap();
    let attempt = observed(&fixture.database).await;
    for field in ["op_lease", "op_terminal_result"] {
        for (malformed, shape) in [
            (Bson::Int64(7), "document"),
            (Bson::Document(doc! {}), "fence"),
            (Bson::Document(doc! {"op_fence": "7"}), "fence"),
            (Bson::Document(doc! {"op_fence": -1_i64}), "fence"),
        ] {
            let written = sandboxes
                .update_one(doc! {"_id": id}, doc! {"$set": {field: malformed}})
                .write_concern(WriteConcern::majority())
                .await
                .unwrap();
            assert_eq!(written.modified_count, 1);
            assert_eq!(
                attempt.commit(&fixture).await,
                Err(SandboxStoreError::Corrupt(format!(
                    "invalid {field} {shape}"
                )))
            );
            attempt.assert_reads_only();
        }
        sandboxes
            .update_one(doc! {"_id": id}, doc! {"$set": {field: Bson::Null}})
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Superseded));
        attempt.assert_reads_only();
        sandboxes
            .update_one(
                doc! {"_id": id},
                doc! {"$set": {"op_lease": lease}, "$unset": {"op_terminal_result": ""}},
            )
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
    }
    assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Superseded));
    attempt.assert_reads_only();
    let removed = sandboxes.delete_one(doc! {"_id": id}).await.unwrap();
    assert_eq!(removed.deleted_count, 1);
    assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Superseded));
    attempt.assert_reads_only();
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn settled_create_reports_invalid_terminal_digest_by_reads_alone() {
    let fixture = executed().await;
    assert_eq!(
        publish(&fixture.store, &fixture, fixture.receipt()).await,
        Ok(Confirmed::Applied(()))
    );
    let sandboxes = &fixture.store.sandboxes;
    let id = fixture.receipt.parent.id.as_str();
    let settled = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    let terminal = settled.get_document("op_terminal_result").unwrap();
    let digest = terminal.get_str("sha256").unwrap();
    let published_at = settled.get_str("op_create_publication_at").unwrap();
    let attempt = observed(&fixture.database).await;
    for update in [
        doc! {"$set": {"op_terminal_result.sha256": 7_i64}},
        doc! {"$set": {"op_terminal_result.sha256": "a".repeat(63)}},
        doc! {"$set": {"op_terminal_result.sha256": "g".repeat(64)}},
        doc! {"$unset": {"op_terminal_result.sha256": ""}},
    ] {
        let result = sandboxes
            .update_one(
                doc! {"_id": id, "op_create_publication_at": published_at},
                update,
            )
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
        assert_eq!(
            attempt.commit(&fixture).await,
            Err(SandboxStoreError::Corrupt(
                "invalid op_terminal_result sha256".into(),
            ))
        );
        attempt.assert_reads_only();
    }
    let restored = sandboxes
        .update_one(
            doc! {"_id": id, "op_create_publication_at": published_at},
            doc! {"$set": {"op_terminal_result.sha256": digest}},
        )
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(restored.modified_count, 1);
    assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Replayed(())));
    attempt.assert_reads_only();
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn settled_create_reports_corrupt_operation_identity_by_reads_alone() {
    let fixture = executed().await;
    assert_eq!(
        publish(&fixture.store, &fixture, fixture.receipt()).await,
        Ok(Confirmed::Applied(()))
    );
    let sandboxes = &fixture.store.sandboxes;
    let id = fixture.receipt.parent.id.as_str();
    let settled = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    let lease = settled.get_document("op_lease").unwrap();
    let phase = lease.get_str("phase").unwrap();
    let published_at = settled.get_str("op_create_publication_at").unwrap();
    let attempt = observed(&fixture.database).await;
    for (field, value) in [
        ("op_id", Bson::Int64(7)),
        ("op_kind", Bson::Int64(7)),
        (
            "op_kind",
            Bson::Document(doc! {"claim_prepared_sandbox": Bson::Null}),
        ),
        ("phase", Bson::Int64(7)),
        ("phase", Bson::Document(doc! {phase: Bson::Null})),
    ] {
        let mut malformed = lease.clone();
        malformed.insert(field, value);
        let written = sandboxes
            .update_one(
                doc! {"_id": id, "op_create_publication_at": published_at},
                doc! {"$set": {"op_lease": malformed}},
            )
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(written.modified_count, 1);
        assert_eq!(
            attempt.commit(&fixture).await,
            Err(SandboxStoreError::Corrupt(
                "invalid Sandbox operation metadata".into()
            ))
        );
        attempt.assert_reads_only();
    }
    let restored = sandboxes
        .update_one(
            doc! {"_id": id, "op_create_publication_at": published_at},
            doc! {"$set": {"op_lease": lease}},
        )
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(restored.modified_count, 1);
    assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Replayed(())));
    attempt.assert_reads_only();
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn settled_create_validates_the_lease_on_the_receipt_matching_read() {
    let fixture = executed().await;
    assert_eq!(
        publish(&fixture.store, &fixture, fixture.receipt()).await,
        Ok(Confirmed::Applied(()))
    );
    let sandboxes = &fixture.store.sandboxes;
    let id = fixture.receipt.parent.id.as_str();
    let settled = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    let original_lease = settled.get_document("op_lease").unwrap();
    let attempt = observed(&fixture.database).await;

    for owner in [Bson::Int64(7), Bson::String("fixture-other-member".into())] {
        let change = doc! {"op_lease.owner_member": owner.clone()};
        assert!(REPLAY_REPLACEMENTS
            .lock()
            .unwrap()
            .insert(id.to_owned(), (sandboxes.clone(), change))
            .is_none());
        assert!(matches!(
            attempt.commit(&fixture).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
        attempt.assert_reads_only();

        let mut changed = settled.clone();
        changed
            .get_document_mut("op_lease")
            .unwrap()
            .insert("owner_member", owner);
        assert_eq!(
            sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap(),
            changed
        );
        let restored = sandboxes
            .update_one(
                doc! {"_id": id},
                doc! {"$set": {"op_lease": original_lease}},
            )
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(restored.modified_count, 1);
    }

    assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Replayed(())));
    attempt.assert_reads_only();
    assert_eq!(
        sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap(),
        settled
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn malformed_earlier_reservation_cannot_end_a_session_or_write() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let sandboxes = &fixture.store.sandboxes;
    let earlier_session = fixture.database.client().start_session().await.unwrap();
    let owner = &fixture.operation.lease.owner_member;
    use mongodb::bson::{spec::BinarySubtype, Binary};

    let prior_lsid = earlier_session.id();
    assert_eq!(prior_lsid.len(), 1);
    let Some(Bson::Binary(prior_uuid)) = prior_lsid.get("id") else {
        panic!("the driver must generate a BSON UUID session ID");
    };
    assert_eq!(prior_uuid.subtype, BinarySubtype::Uuid);
    assert_eq!(prior_uuid.bytes.len(), 16);
    let prior = record(&fixture, prior_lsid.clone(), owner);
    let mut successor = fixture.operation.clone();
    successor.lease = successor
        .lease
        .take_over("fixture-recovery-member".into(), now_ms())
        .unwrap();
    assert_eq!(super::super::recoverable(&successor, &prior), Ok(true));
    for field in ["owner_member", "owner_epoch"] {
        let mut malformed = prior.clone();
        malformed.remove(field).unwrap();
        assert!(matches!(
            super::super::recoverable(&successor, &malformed),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    let mut invalid_epoch = prior.clone();
    invalid_epoch.insert("owner_epoch", -1_i64);
    assert!(matches!(
        super::super::recoverable(&successor, &invalid_epoch),
        Err(SandboxStoreError::Corrupt(_))
    ));

    let mut invalid_fence = prior;
    invalid_fence.insert("op_fence", 0_i64);
    let invalid_ids = [
        Bson::String("bad-session-id".into()),
        Bson::Binary(Binary {
            subtype: BinarySubtype::Generic,
            bytes: prior_uuid.bytes.clone(),
        }),
        Bson::Binary(Binary {
            subtype: BinarySubtype::Uuid,
            bytes: vec![0; 15],
        }),
    ];
    let mut cases = vec![
        Bson::String("invalid reservation".into()),
        Bson::Document(invalid_fence),
    ];
    let mut missing_id = prior_lsid.clone();
    missing_id.remove("id").unwrap();
    cases.push(Bson::Document(record(&fixture, missing_id, owner)));
    let mut extra_field = prior_lsid.clone();
    extra_field.insert("unexpected", true);
    cases.push(Bson::Document(record(&fixture, extra_field, owner)));
    for invalid in invalid_ids {
        let mut lsid = prior_lsid.clone();
        lsid.insert("id", invalid);
        cases.push(Bson::Document(record(&fixture, lsid, owner)));
    }
    for malformed in cases {
        let written = sandboxes
            .update_one(
                doc! {"_id": id},
                doc! {"$set": {PUBLICATION_SESSION: &malformed}},
            )
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(written.modified_count, 1);
        let before = rows(&fixture).await;
        let attempt = observed(&fixture.database).await;
        assert!(matches!(
            attempt.commit(&fixture).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
        attempt.assert_reads_only();
        assert_eq!(rows(&fixture).await, before);
    }
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn poisoned_running_attempt_registry_withholds_publication() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let sandboxes = &fixture.store.sandboxes;
    let earlier_session = fixture.database.client().start_session().await.unwrap();
    let owner = &fixture.operation.lease.owner_member;
    let prior = record(&fixture, earlier_session.id().clone(), owner);
    let written = sandboxes
        .update_one(
            doc! {"_id": id},
            doc! {"$set": {PUBLICATION_SESSION: prior}},
        )
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(written.modified_count, 1);

    let registry = Arc::new(Mutex::new(std::collections::HashSet::new()));
    let poisoned = std::panic::catch_unwind(|| {
        let _running = registry.lock().unwrap();
        panic!("fixture registry poison");
    });
    assert!(poisoned.is_err());
    let before = rows(&fixture).await;
    let attempt = observed(&fixture.database).await;
    assert!(matches!(
        RUNNING_OVERRIDE.scope(registry, attempt.commit(&fixture)).await,
        Err(SandboxStoreError::Unavailable(message))
            if message == "Create publication running-attempt registry poisoned"
    ));
    attempt.assert_reads_only();
    assert_eq!(rows(&fixture).await, before);
    fixture.database.drop().await.unwrap();
}
