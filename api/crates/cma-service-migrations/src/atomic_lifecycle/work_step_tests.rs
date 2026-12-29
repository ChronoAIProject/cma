use super::*;

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn fresh_convergence_publishes_no_legacy_work_step() {
    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let rotation = sandbox(
        "rotation",
        "credential_rotating",
        "deliver_rotated_credential",
    );
    let creation = sandbox("creation", "provisioning", "provision_runtime");
    let mut revive = sandbox("revive", "reviving", "run_lifecycle_operation");
    revive
        .get_document_mut("record")
        .unwrap()
        .insert("lifecycle", doc! {"operation": {"purpose": "revive"}});
    let mut settled = sandbox("settled", "active", "none");
    settled.insert("shard_id", i32::from(sandbox_shard_id("settled")));
    sandboxes
        .insert_many([&rotation, &creation, &revive, &settled])
        .await
        .unwrap();

    let (runner, manifest) = runner(&db).await;
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "completed"
    );
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], true);
    let stored = rows(&db, convergence::SANDBOXES).await;
    let statuses: Vec<_> = stored
        .iter()
        .map(|row| {
            assert!(!has_step(row));
            let status = row.get_str("status").unwrap();
            let record = row.get_document("record").unwrap();
            assert_eq!(record.get_str("status").unwrap(), status);
            (row.get_str("_id").unwrap(), status)
        })
        .collect();
    assert_eq!(
        statuses,
        [
            ("creation", "failed"),
            ("revive", "paused"),
            ("rotation", "active"),
            ("settled", "active"),
        ]
    );
    let filter = doc! {"record.work.step": {"$exists": true}};
    assert_eq!(sandboxes.count_documents(filter).await.unwrap(), 0);
    assert_eq!(stored[3], without_step(&settled));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn rows_from_an_earlier_completed_apply_lose_only_the_settled_step() {
    const FOLLOWUP_SOURCE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    const DIGEST: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

    let db = crate::tests::fixture().await;
    let sandboxes = db.collection::<Document>(convergence::SANDBOXES);
    let (runner, manifest) = runner(&db).await;
    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "completed"
    );
    let ledger = db.collection::<Document>(crate::tests::LEDGER);
    let completion = doc! {"_id": format!("completed:{MIGRATION_ID}")};
    let receipt = ledger.find_one(completion.clone()).await.unwrap().unwrap();

    // Rows as the earlier convergence published them, with their shards.
    let published = |id: &str, status: &str| {
        let mut row = sandbox(id, status, "none");
        row.insert("shard_id", i32::from(sandbox_shard_id(id)));
        let work = row
            .get_document_mut("record")
            .and_then(|record| record.get_document_mut("work"))
            .unwrap();
        work.remove("lease");
        work.insert("attempts", 0_i32);
        row
    };
    let mut repaired = Vec::new();
    for (id, status) in [
        ("published-active", "active"),
        ("published-failed", "failed"),
        ("published-paused", "paused"),
        ("published-retired", "retired"),
    ] {
        repaired.push(published(id, status));
    }
    // A sealed receipt hashes the record with its step. A pending legacy step
    // and a row written by the current writer are not settled steps either.
    let mut sealed = published("sealed-retired", "retired");
    sealed.extend(doc! {
        "channel_retirement_finalization": {"schema_version": 1_i32},
        "channel_history_seal": "a".repeat(64),
    });
    let mut pending = published("pending-retiring", "retiring");
    pending.insert("work_pending", true);
    pending
        .get_document_mut("record")
        .and_then(|record| record.get_document_mut("work"))
        .unwrap()
        .insert("step", doc! {"kind": "stop_agents"});
    let current = without_step(&published("current-active", "active"));
    let retained = [sealed, pending, current];
    sandboxes
        .insert_many(repaired.iter().chain(&retained))
        .await
        .unwrap();
    let before = rows(&db, convergence::SANDBOXES).await;
    let ledger_before = rows(&db, crate::tests::LEDGER).await;

    // Plan and status detect the retained step without writing.
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], false);
    assert_eq!(runner.status(manifest).await.unwrap()["completed"], true);
    assert_eq!(rows(&db, convergence::SANDBOXES).await, before);
    assert_eq!(rows(&db, crate::tests::LEDGER).await, ledger_before);

    let followup_image = format!("example.invalid/followup/{SERVICE}@sha256:{DIGEST}");
    let invalid_image = format!("example.invalid/followup/fixture-other@sha256:{DIGEST}");
    let checksum = manifest.checksum();
    for supplied_checksum in ["invalid", checksum.as_str()] {
        assert_eq!(
            runner
                .prepare_after_completion(
                    manifest,
                    supplied_checksum,
                    Release {
                        source: FOLLOWUP_SOURCE,
                        image: &invalid_image,
                    },
                    || async { panic!("invalid release reached inspection") },
                    || async { panic!("invalid release reached preparation") },
                )
                .await
                .unwrap_err(),
            "migration requires the service's immutable release identity",
        );
    }
    assert_eq!(rows(&db, convergence::SANDBOXES).await, before);
    assert_eq!(rows(&db, crate::tests::LEDGER).await, ledger_before);

    let prepared = apply(
        &runner,
        &checksum,
        Release {
            source: FOLLOWUP_SOURCE,
            image: &followup_image,
        },
    )
    .await
    .unwrap();
    assert_eq!(prepared["outcome"], "prepared");
    assert_eq!(plan(&runner).await.unwrap()["postcondition_ready"], true);
    let stored = rows(&db, convergence::SANDBOXES).await;
    assert_eq!(stored.len(), repaired.len() + retained.len());
    for expected in repaired
        .iter()
        .map(without_step)
        .chain(retained.iter().cloned())
    {
        let id = expected.get_str("_id").unwrap();
        let row = stored
            .iter()
            .find(|row| row.get_str("_id").ok() == Some(id));
        assert_eq!(row, Some(&expected), "{id}");
    }
    // The original completion stays intact; the repair has its own attempt.
    assert_eq!(
        ledger.find_one(completion).await.unwrap(),
        Some(receipt.clone())
    );
    let initial_attempt = doc! {"_id": receipt.get_str("attempt").unwrap()};
    let initial = ledger.find_one(initial_attempt).await.unwrap().unwrap();
    assert!(ledger_before.contains(&initial));
    let status = runner.status(manifest).await.unwrap();
    let followup = &status["latest_attempt"];
    assert_ne!(
        followup["_id"].as_str().unwrap(),
        receipt.get_str("attempt").unwrap(),
    );
    assert_eq!(followup["outcome"], "completed");
    assert_eq!(followup["source"], FOLLOWUP_SOURCE);
    assert_eq!(followup["image"], followup_image.as_str());
    let attempts = |rows: &[Document]| {
        rows.iter()
            .filter(|row| {
                row.get_str("kind").ok() == Some("attempt")
                    && row.get_str("migration").ok() == Some(MIGRATION_ID)
            })
            .map(|row| {
                assert_eq!(row.get_str("checksum").unwrap(), manifest.checksum());
                row.get_str("outcome").unwrap().to_owned()
            })
            .collect::<Vec<_>>()
    };
    let ledger_after = rows(&db, crate::tests::LEDGER).await;
    assert_eq!(attempts(&ledger_before), ["completed"]);
    assert_eq!(attempts(&ledger_after), ["completed", "completed"]);
    assert_eq!(receipt.get_str("checksum").unwrap(), manifest.checksum());

    assert_eq!(
        run(&runner, manifest).await.unwrap()["outcome"],
        "already_completed"
    );
    assert_eq!(rows(&db, convergence::SANDBOXES).await, stored);
    assert_eq!(rows(&db, crate::tests::LEDGER).await, ledger_after);
    db.drop().await.unwrap();
}
