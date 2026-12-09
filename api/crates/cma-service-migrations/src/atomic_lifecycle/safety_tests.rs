use super::*;

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn cutover_preserves_home_release_evidence_and_credential_custody() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let runtime = doc! {
        "runtime_id": "fixture-runtime",
        "runtime_version": "fixture-image",
        "provision_generation": 2_i64,
        "bound_at": "2026-01-01T00:00:00Z",
    };
    let reservation = doc! {"operation_id": "fixture-provision", "generation": 3_i64};
    let mut expected_debts = Vec::new();
    for (id, status, has_runtime, has_reservation) in [
        ("install-runtime", "installing", true, false),
        ("install-reservation", "installing", false, true),
        ("provision-runtime", "provisioning", true, false),
        ("provision-reservation", "provisioning", false, true),
        ("install-both", "installing", true, true),
    ] {
        let mut row = sandbox(id, status, "none");
        let record = row.get_document_mut("record").unwrap();
        let mut payload = doc! {};
        if has_runtime {
            record.insert("runtime", runtime.clone());
            payload.insert("legacy_runtime", runtime.clone());
        }
        if has_reservation {
            record.insert(
                "lifecycle",
                doc! {"runtime_provision": &reservation, "home": null},
            );
            payload.insert("legacy_runtime_provision", reservation.clone());
        }
        expected_debts.push((id, payload));
        sandboxes.insert_one(row).await.unwrap();
    }

    let credential = doc! {
        "current": {"provider_key_id": "fixture-current"},
        "pending": {"provider_key_id": "fixture-pending"},
        "revoke_debt": [{"provider_key_id": "fixture-old"}],
    };
    let lifecycle = doc! {"home": {"receipt": {"storage_reference": "fixture-home"}}};
    for (id, step) in [
        ("rotation-idle", "none"),
        ("rotation-pending", "deliver_rotated_credential"),
    ] {
        let mut row = sandbox(id, "credential_rotating", step);
        let record = row.get_document_mut("record").unwrap();
        record.insert("runtime", runtime.clone());
        record.insert("credential", credential.clone());
        record.insert("lifecycle", lifecycle.clone());
        sandboxes.insert_one(row).await.unwrap();
    }
    let untouched = sandbox("provision-unallocated", "provisioning", "none");
    sandboxes.insert_one(untouched).await.unwrap();

    let (runner, manifest) = runner(&db).await;
    let before = rows(&db, convergence::SANDBOXES).await;
    let ledger_before = rows(&db, crate::tests::LEDGER).await;
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert_eq!(runner.status(manifest).await.unwrap()["completed"], false);
    assert_eq!(rows(&db, convergence::SANDBOXES).await, before);
    assert_eq!(rows(&db, crate::tests::LEDGER).await, ledger_before);
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "completed"
    );
    assert_eq!(runner.status(manifest).await.unwrap()["completed"], true);
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], true);

    let stored = rows(&db, convergence::SANDBOXES).await;
    let debts = rows(&db, OUTBOX_DEBTS).await;
    assert_eq!(debts.len(), expected_debts.len());
    let find = |id| {
        stored
            .iter()
            .find(|row| row.get_str("_id").ok() == Some(id))
            .unwrap()
    };
    for (id, payload) in expected_debts {
        let row = find(id);
        assert_eq!(row.get_str("status").unwrap(), "failed");
        assert!(row.get_bool("owner_slot_released").unwrap());
        let debt = debts
            .iter()
            .find(|row| row.get_str("sandbox_id").ok() == Some(id))
            .unwrap();
        assert_eq!(
            debt.get_str("_id").unwrap(),
            debt_key(id, HOME_STORAGE_RELEASE, 7)
        );
        assert_eq!(debt.get_str("kind").unwrap(), HOME_STORAGE_RELEASE);
        assert_eq!(debt.get_str("status").unwrap(), PENDING);
        assert_eq!(debt.get_document("payload").unwrap(), &payload);
    }
    for id in ["rotation-idle", "rotation-pending"] {
        let row = find(id);
        assert_eq!(row.get_str("status").unwrap(), "active");
        assert!(!row.get_bool("work_pending").unwrap());
        let record = row.get_document("record").unwrap();
        assert_eq!(record.get_str("status").unwrap(), "active");
        assert!(!has_step(row));
        assert_eq!(record.get_document("runtime").unwrap(), &runtime);
        assert_eq!(record.get_document("credential").unwrap(), &credential);
        assert_eq!(record.get_document("lifecycle").unwrap(), &lifecycle);
    }
    assert_eq!(
        find("provision-unallocated").get_str("status").unwrap(),
        "provisioning"
    );
    let ledger = rows(&db, crate::tests::LEDGER).await;
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "already_completed"
    );
    assert_eq!(rows(&db, convergence::SANDBOXES).await, stored);
    assert_eq!(rows(&db, OUTBOX_DEBTS).await, debts);
    assert_eq!(rows(&db, crate::tests::LEDGER).await, ledger);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn obsolete_status_in_either_projection_prevents_a_ready_cutover() {
    let db = crate::tests::fixture().await;
    schema::register(&db).await.unwrap();
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let (runner, manifest) = runner(&db).await;
    let row = doc! {"_id": "mismatched", "status": "active", "record": {"status": "installing"},
    "work_pending": false, "shard_id": 42};
    sandboxes.insert_one(row.clone()).await.unwrap();
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert!(run(&runner, manifest).await.is_err());
    assert_eq!(runner.status(manifest).await.unwrap()["completed"], false);
    assert_eq!(rows(&db, convergence::SANDBOXES).await, vec![row]);

    sandboxes
        .delete_one(doc! {"_id": "mismatched"})
        .await
        .unwrap();
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "completed"
    );
    sandboxes
        .insert_one(
            doc! {"_id": "stale-writer", "status": "credential_rotating",
            "record": {"status": "active"}, "work_pending": false, "shard_id": 42},
        )
        .await
        .unwrap();
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert_eq!(
        run(&runner, manifest).await.unwrap_err(),
        "completed migration postcondition drift"
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn ambiguous_provisioning_allocation_blocks_completion_without_consuming_evidence() {
    let db = crate::tests::fixture().await;
    schema::register(&db).await.unwrap();
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let (runner, manifest) = runner(&db).await;
    let mut row = sandbox("ambiguous-provision", "provisioning", "none");
    row.insert("status", "active");
    row.insert("shard_id", 42);
    let reservation = doc! {"operation_id": "fixture-reservation", "generation": 3_i64};
    row.get_document_mut("record")
        .unwrap()
        .insert("lifecycle", doc! {"runtime_provision": &reservation});
    sandboxes.insert_one(row.clone()).await.unwrap();

    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert_eq!(
        run(&runner, manifest).await.unwrap_err(),
        "migration postcondition unavailable"
    );
    assert_eq!(runner.status(manifest).await.unwrap()["completed"], false);
    assert_eq!(rows(&db, convergence::SANDBOXES).await, vec![row]);
    assert!(rows(&db, OUTBOX_DEBTS).await.is_empty());

    sandboxes
        .delete_one(doc! {"_id": "ambiguous-provision"})
        .await
        .unwrap();
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "completed"
    );
    let mut live = sandbox("new-provision", "provisioning", "provision_runtime");
    live.insert("shard_id", 42);
    live.get_document_mut("record")
        .unwrap()
        .insert("lifecycle", doc! {"runtime_provision": reservation});
    sandboxes.insert_one(live.clone()).await.unwrap();
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], true);
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "already_completed"
    );
    assert_eq!(rows(&db, convergence::SANDBOXES).await, vec![live]);
    assert!(rows(&db, OUTBOX_DEBTS).await.is_empty());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn forward_cutover_preserves_wave_one_receipts_and_repairs_bound_home_debt() {
    let db = crate::tests::fixture().await;
    crate::tests::grant_fixture_operator(&db, LEDGER).await;
    let previous = wave_one::MANIFEST;
    let previous_runner = Runner::new(&db, LEDGER, SERVICE, &[previous]);
    previous_runner
        .activate("fixture Wave 1 cutover")
        .await
        .unwrap();
    let release = Release {
        source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    };
    let lease = previous_runner
        .claim(previous, &release, false)
        .await
        .unwrap();
    let runner = super::super::runner(&db).await.unwrap();
    let current = runner.manifest(MIGRATION_ID).unwrap();
    assert_eq!(runner.status(current).await.unwrap()["active"], previous.id);
    assert_eq!(
        run(&runner, current).await.unwrap_err(),
        "migration lease held or an interrupted effect requires reconciliation"
    );
    schema::register(&db).await.unwrap();
    previous_runner.finish(&lease, true, false).await.unwrap();
    assert_eq!(
        previous_runner.status(previous).await.unwrap()["completed"],
        true
    );
    super::super::revive_drain::bootstrap(&runner, &release)
        .await
        .unwrap();
    let previous_receipts: Vec<_> = rows(&db, LEDGER)
        .await
        .into_iter()
        .filter(|row| row.get_str("migration").ok() == Some(previous.id))
        .collect();
    assert_eq!(previous_receipts.len(), 2);

    let mut converted = sandbox("wave-one-failed", "failed", "none");
    converted.insert("owner_slot_released", true);
    converted.insert("shard_id", i32::from(sandbox_shard_id("wave-one-failed")));
    let runtime = doc! {"runtime_id": "fixture-bound-runtime", "runtime_version": "fixture-image"};
    let record = converted.get_document_mut("record").unwrap();
    record.insert(
        "failure",
        doc! {
            "class": "provisioning_failed", "detail": wave_one::CREATION_FAILURE_DETAIL,
        },
    );
    record.insert("runtime", runtime.clone());
    record.insert("work", doc! {"step": {"kind": "none"}, "next_fence": 8_i64});
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    sandboxes.insert_one(converted.clone()).await.unwrap();

    let mut unknown = converted.clone();
    unknown.insert("_id", "wave-one-missing-allocation");
    unknown.insert(
        "shard_id",
        i32::from(sandbox_shard_id("wave-one-missing-allocation")),
    );
    let record = unknown.get_document_mut("record").unwrap();
    record.insert("id", "wave-one-missing-allocation");
    record.remove("runtime");
    record.insert("lifecycle", doc! {"runtime_generation_high_water": 1_i64});
    sandboxes.insert_one(unknown.clone()).await.unwrap();

    let before = rows(&db, convergence::SANDBOXES).await;
    let ledger_before = rows(&db, LEDGER).await;
    let reason = "Wave 1 allocation evidence requires operator reconciliation";
    assert_eq!(plan(&runner).await.unwrap_err(), reason);
    assert_eq!(run(&runner, current).await.unwrap_err(), reason);
    assert_eq!(runner.status(current).await.unwrap()["completed"], false);
    assert_eq!(rows(&db, convergence::SANDBOXES).await, before);
    assert_eq!(rows(&db, LEDGER).await, ledger_before);
    assert!(rows(&db, OUTBOX_DEBTS).await.is_empty());
    sandboxes
        .delete_one(doc! {"_id": "wave-one-missing-allocation"})
        .await
        .unwrap();

    let mut installing = sandbox("wave-two-installing", "installing", "none");
    let reservation = doc! {"operation_id": "fixture-reservation", "generation": 1_i64};
    installing.get_document_mut("record").unwrap().insert(
        "lifecycle",
        doc! {"runtime_generation_high_water": 1_i64, "runtime_provision": &reservation},
    );
    sandboxes.insert_one(installing).await.unwrap();

    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert_eq!(run(&runner, current).await.unwrap()["outcome"], "completed");
    assert_eq!(runner.status(current).await.unwrap()["completed"], true);
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], true);
    let sandboxes = rows(&db, convergence::SANDBOXES).await;
    assert_eq!(sandboxes.len(), 2);
    assert_eq!(sandboxes[0], without_step(&converted));
    assert_eq!(sandboxes[1].get_str("status").unwrap(), "failed");
    let debts = rows(&db, OUTBOX_DEBTS).await;
    assert_eq!(debts.len(), 2);
    for (id, payload) in [
        ("wave-one-failed", doc! {"legacy_runtime": runtime}),
        (
            "wave-two-installing",
            doc! {"legacy_runtime_provision": reservation},
        ),
    ] {
        let key = debt_key(id, HOME_STORAGE_RELEASE, 7);
        let debt = debts
            .iter()
            .find(|row| row.get_str("_id").ok() == Some(key.as_str()))
            .unwrap();
        assert_eq!(debt.get_document("payload").unwrap(), &payload);
    }
    let ledger = rows(&db, LEDGER).await;
    let retained: Vec<_> = ledger
        .iter()
        .filter(|row| row.get_str("migration").ok() == Some(previous.id))
        .cloned()
        .collect();
    assert_eq!(retained, previous_receipts);
    assert_eq!(
        run(&runner, current).await.unwrap()["outcome"],
        "already_completed"
    );
    assert_eq!(rows(&db, convergence::SANDBOXES).await, sandboxes);
    assert_eq!(rows(&db, OUTBOX_DEBTS).await, debts);
    assert_eq!(rows(&db, LEDGER).await, ledger);
    db.drop().await.unwrap();
}
