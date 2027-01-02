#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_provider_change_after_a_successful_page_stops_the_next_page() {
    let db = database().await;
    seed(&db).await;
    let rows: Vec<Document> = (0..1_200)
        .map(|n| doc! {"_id": format!("log_page_{n:05}"), "agent_id": "agt_owned", "seq": i64::from(n) + 1})
        .collect();
    db.collection::<Document>("agent_log")
        .insert_many(rows)
        .await
        .unwrap();
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let mut deletion = at_step(&db, &store, "erase_records").await;
    let owner = SubjectId::new(OWNER);
    let runtime = Arc::new(Runtime::default());
    let erasure = executor(&db, Arc::default(), runtime.clone()).await;
    // Owner rows reachable from the personal Sandbox.
    let logs = || async {
        db.collection::<Document>("agent_log")
            .count_documents(doc! {"agent_id": "agt_owned"})
            .await
            .unwrap()
            + db.collection::<Document>("agents")
                .count_documents(doc! {"_id": "agt_owned"})
                .await
                .unwrap()
    };
    // Run bounded pages (with the fixture's zero-length drain) until one erases.
    let mut checkpoint = checkpoint::Checkpoint::default();
    for _ in 0..400 {
        checkpoint.cursor.test_drain_seconds = Some(0);
        let outcome = records::run(&erasure, &deletion, &owner, checkpoint)
            .await
            .unwrap();
        checkpoint = resumed(&mut deletion, outcome);
        if !checkpoint.counts.is_empty() {
            break;
        }
    }
    let after_first = logs().await;
    assert!(
        !checkpoint.counts.is_empty(),
        "a destructive page committed its counts"
    );
    let counts = checkpoint.counts.clone();
    // The provider changes between two destructive pages: no next page runs.
    runtime.live.lock().unwrap().insert("sbx_owned".into());
    checkpoint.cursor.test_drain_seconds = Some(0);
    let held = handed_back(
        records::run(&erasure, &deletion, &owner, checkpoint)
            .await
            .unwrap(),
    );
    assert_eq!(logs().await, after_first);
    assert_eq!(held.counts, counts);
    assert!(present(&db, "sandboxes", "sbx_owned").await);
    db.drop().await.unwrap();
}

/// A receipt completed through the store's real completing transaction,
/// which writes its identity-free evidence row.
pub(super) async fn completed_receipt(
    db: &Database,
    store: &MongoAccountDeletionStore,
) -> (AccountDeletionId, String) {
    let requested = at_step(db, store, "verify_no_residue").await;
    let mut claimed = store
        .claim_due(
            "replica-a",
            &layer2_core::now_rfc3339(),
            Duration::from_secs(30),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, requested.id);
    let lease = claimed.work.lease.clone().unwrap();
    let at = layer2_core::now_rfc3339();
    claimed.residue = Some(layer2_core::account_deletion::ResidueReport {
        keys: layer2_core::account_deletion::KeyReceipt {
            remaining: 0,
            empty_at: Some(at.clone()),
        },
        ..Default::default()
    });
    let revision = claimed.revision;
    let event = claimed
        .complete(lease.fence, &at, Duration::from_secs(3600))
        .unwrap();
    let census = checkpoint::Checkpoint {
        sandbox_ids: vec!["sbx_original".into()],
        ..checkpoint::Checkpoint::default()
    };
    let drain = super::super::DrainReceipt {
        started_at_ms: 1_000,
        deadline_at_ms: 121_000,
        reached_at_ms: 121_000,
        qualified_ms: 120_000,
    };
    let evidence = evidence::completion(&claimed, &census, &drain);
    store
        .commit(
            claimed.clone(),
            vec![event],
            revision,
            Some(&lease.token),
            Some(evidence),
        )
        .await
        .unwrap();
    (claimed.id, claimed.completed_at.unwrap())
}

/// One worker tick that commits, then the receipt it left.
async fn tick_once(
    erasure: &AccountErasureWorker,
    store: &MongoAccountDeletionStore,
    id: &AccountDeletionId,
) -> AccountDeletion {
    let deadline = Instant::now() + Duration::from_secs(20);
    while matches!(erasure.tick().await.unwrap(), ErasureTick::Idle) {
        assert!(Instant::now() < deadline, "the receipt never came due");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    store.get(id).await.unwrap().unwrap()
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_worker_holds_pages_and_completion_until_the_native_census_resolves() {
    let db = database().await;
    seed(&db).await;
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let runtime = Arc::new(Runtime::default());
    let erasure = worker(
        &store,
        executor(&db, Arc::default(), runtime.clone())
            .await
            .with_blobs(Some(Arc::new(Objects::default())))
            .with_gateway(Some(Arc::new(Gateway::default()))),
        "replica-a",
    );
    let deletion = at_step(&db, &store, "erase_records").await;
    let custody = || async {
        for (collection, id) in [
            ("sandboxes", "sbx_owned"),
            ("agents", "agt_owned"),
            ("agent_log", "log_owned"),
        ] {
            assert!(present(&db, collection, id).await, "{collection}/{id}");
        }
    };
    let drain_opened = || async {
        let row = db
            .collection::<Document>(PROGRESS)
            .find_one(doc! {"_id": deletion.id.as_str()})
            .await
            .unwrap();
        checkpoint_drain_opened(row.as_ref()).expect("readable drain checkpoint")
    };
    // An unresolvable child (a failed census) retries without a page.
    runtime.native_down.store(true, Ordering::SeqCst);
    let held = tick_once(&erasure, &store, &deletion.id).await;
    assert_eq!(
        (held.status, held.step),
        (AccountDeletionStatus::Running, ErasureStep::EraseRecords)
    );
    assert_eq!(held.work.attempts, 1);
    custody().await;
    assert!(!drain_opened().await);
    // A surviving scoped Pod holds every page as well.
    runtime.native_down.store(false, Ordering::SeqCst);
    runtime.native.lock().unwrap().push("pod:orphan".into());
    let held = tick_once(&erasure, &store, &deletion.id).await;
    assert_eq!(held.step, ErasureStep::EraseRecords);
    custody().await;
    assert!(!drain_opened().await);
    // A fresh complete census permits the qualified engine: its drain opens.
    runtime.native.lock().unwrap().clear();
    for _ in 0..3 {
        tick_once(&erasure, &store, &deletion.id).await;
        if drain_opened().await {
            break;
        }
    }
    assert!(
        drain_opened().await,
        "the engine runs once the census is clean"
    );

    // At VerifyNoResidue an unresolved census leaves the receipt open with no
    // completion event or evidence; a clean one completes it.
    let clean = database().await;
    qualify(&clean, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&clean).await.unwrap();
    use crate::store::auth::SUBJECTS;
    put(&clean, SUBJECTS, doc! {"_id":OWNER}).await;
    put(&clean, SUBJECTS, doc! {"_id":OTHER}).await;
    let provider = Arc::new(Provider::default());
    provider.retry_return.store(true, Ordering::SeqCst);
    let erasure = worker(
        &store,
        executor(&clean, provider.clone(), runtime.clone())
            .await
            .with_blobs(Some(Arc::new(Objects::default())))
            .with_gateway(Some(Arc::new(Gateway::default()))),
        "replica-a",
    );
    let verifying = at_step(&clean, &store, "verify_no_residue").await;
    // EraseRecords already erased the request's own owner-keyed admission fence.
    clean
        .collection::<Document>("sandbox_admissions")
        .delete_many(doc! {})
        .await
        .unwrap();
    let reached = mongodb::bson::DateTime::now().timestamp_millis() - 1_000;
    let progress = checkpoint::Checkpoint {
        sandbox_ids: vec!["sbx_original".into()],
        drain: Some(super::super::DrainReceipt {
            started_at_ms: reached - 120_000,
            deadline_at_ms: reached,
            reached_at_ms: reached,
            qualified_ms: 120_000,
        }),
        ..checkpoint::Checkpoint::default()
    };
    put(
        &clean,
        PROGRESS,
        doc! {"_id": verifying.id.as_str(), "receipt_revision": 0_i64, "fence": 0_i64,
        "token": "seeded", "checkpoint": progress.encode().0},
    )
    .await;
    runtime.native_down.store(true, Ordering::SeqCst);
    let open = tick_once(&erasure, &store, &verifying.id).await;
    assert_eq!(open.status, AccountDeletionStatus::Running);
    assert!(open.completed_at.is_none());
    assert!(!present(&clean, DRAIN_EVIDENCE, verifying.id.as_str()).await);
    assert_eq!(provider.return_attempts.load(Ordering::SeqCst), 0);
    runtime.native_down.store(false, Ordering::SeqCst);
    // A clean census now reaches the binding read. A transient failure keeps
    // both the selected subject and the receipt for the next worker.
    let waiting = tick_once(&erasure, &store, &verifying.id).await;
    assert_eq!(waiting.status, AccountDeletionStatus::Running);
    assert_eq!(waiting.step, ErasureStep::VerifyNoResidue);
    assert_eq!(provider.return_attempts.load(Ordering::SeqCst), 1);
    assert!(present(&clean, SUBJECTS, OWNER).await);
    assert!(!present(&clean, DRAIN_EVIDENCE, verifying.id.as_str()).await);
    let completed = drive(
        &erasure,
        &store,
        &verifying.id,
        Duration::from_secs(30),
        |receipt| receipt.status != AccountDeletionStatus::Running,
    )
    .await;
    assert_eq!(
        completed.status,
        AccountDeletionStatus::Completed,
        "{:?}",
        completed.block
    );
    assert!(present(&clean, DRAIN_EVIDENCE, verifying.id.as_str()).await);
    assert_eq!(provider.return_attempts.load(Ordering::SeqCst), 2);
    assert!(!present(&clean, SUBJECTS, OWNER).await);
    assert!(present(&clean, SUBJECTS, OTHER).await);
    db.drop().await.unwrap();
    clean.drop().await.unwrap();
}

fn checkpoint_drain_opened(row: Option<&Document>) -> Result<bool, &'static str> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use mongodb::bson::{self, Bson};

    let Some(row) = row else {
        return Ok(false);
    };
    let encoded = row
        .get_str("checkpoint")
        .map_err(|_| "invalid checkpoint field")?;
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "invalid checkpoint base64")?;
    let document =
        Document::from_reader(bytes.as_slice()).map_err(|_| "invalid checkpoint BSON")?;
    let cursor = document
        .get_document("cursor")
        .map_err(|_| "invalid checkpoint cursor")?;

    // The writer emits even unset drain fields. Require them before the
    // checkpoint decoder can supply defaults.
    for field in ["drain_started", "drain_until", "drain_reached"] {
        if !matches!(cursor.get(field), Some(Bson::Null | Bson::DateTime(_))) {
            return Err(field);
        }
    }
    if !matches!(
        cursor.get("drain_seconds"),
        Some(Bson::Null | Bson::Int64(_))
    ) {
        return Err("invalid checkpoint drain seconds");
    }
    if !matches!(cursor.get("drain_complete"), Some(Bson::Boolean(_))) {
        return Err("invalid checkpoint drain completion");
    }
    if !matches!(document.get("drain"), Some(Bson::Null | Bson::Document(_))) {
        return Err("invalid checkpoint drain receipt");
    }

    let checkpoint: checkpoint::Checkpoint =
        bson::deserialize_from_slice(&bytes).map_err(|_| "invalid checkpoint BSON")?;
    let cursor = checkpoint.cursor;
    if cursor.drain_started.is_none()
        && (cursor.drain_until.is_some()
            || cursor.drain_reached.is_some()
            || cursor.drain_seconds.is_some()
            || cursor.drain_complete
            || checkpoint.drain.is_some())
    {
        return Err("checkpoint has drain evidence without a start");
    }
    Ok(cursor.drain_started.is_some())
}

#[test]
fn malformed_checkpoint_cannot_prove_no_drain() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use mongodb::bson::{Bson, DateTime};

    let unopened = checkpoint::Checkpoint::default();
    let mut opened = unopened.clone();
    opened.cursor.drain_started = Some(DateTime::from_millis(1_000));
    opened.cursor.drain_until = Some(DateTime::from_millis(121_000));
    opened.cursor.drain_seconds = Some(120);

    let mut completed = opened.clone();
    completed.cursor.drain_reached = completed.cursor.drain_until;
    completed.cursor.drain_complete = true;
    completed.drain = Some(completed.cursor.drain_receipt().unwrap());

    let progress_row = |checkpoint: Bson| {
        doc! {
            "_id": "erasure-fixture", "receipt_revision": 2_i64, "fence": 1_i64,
            "token": "fixture-token", "checkpoint": checkpoint,
        }
    };
    assert_eq!(checkpoint_drain_opened(None), Ok(false));
    for (checkpoint, expected) in [(&unopened, false), (&opened, true), (&completed, true)] {
        let row = progress_row(Bson::String(checkpoint.encode().0));
        assert_eq!(checkpoint_drain_opened(Some(&row)), Ok(expected));
    }

    let encoded = opened.encode();
    let bytes = STANDARD.decode(&encoded.0).unwrap();
    let written = Document::from_reader(bytes.as_slice()).unwrap();
    let row = |checkpoint: &Document| {
        progress_row(Bson::String(STANDARD.encode(checkpoint.to_vec().unwrap())))
    };
    let mut missing_checkpoint = progress_row(Bson::Null);
    missing_checkpoint.remove("checkpoint");
    for invalid in [
        missing_checkpoint,
        progress_row(Bson::Int64(7)),
        progress_row(Bson::String("!".into())),
        progress_row(Bson::String(STANDARD.encode(b"invalid BSON"))),
        row(&doc! {}),
    ] {
        assert!(
            checkpoint_drain_opened(Some(&invalid)).is_err(),
            "{invalid:?}"
        );
    }
    for (field, wrong_type) in [("cursor", Bson::Int64(1)), ("drain", Bson::Boolean(false))] {
        let mut missing = written.clone();
        missing.remove(field);
        assert!(
            checkpoint_drain_opened(Some(&row(&missing))).is_err(),
            "missing {field}"
        );
        let mut mistyped = written.clone();
        mistyped.insert(field, wrong_type);
        assert!(
            checkpoint_drain_opened(Some(&row(&mistyped))).is_err(),
            "mistyped {field}"
        );
    }
    for (field, wrong_type) in [
        ("drain_started", Bson::Int64(1_000)),
        ("drain_until", Bson::Int64(121_000)),
        ("drain_reached", Bson::Boolean(false)),
        ("drain_seconds", Bson::Int32(120)),
        ("drain_complete", Bson::Null),
    ] {
        let mut missing = written.clone();
        missing.get_document_mut("cursor").unwrap().remove(field);
        assert!(
            checkpoint_drain_opened(Some(&row(&missing))).is_err(),
            "missing {field}"
        );
        let mut mistyped = written.clone();
        mistyped
            .get_document_mut("cursor")
            .unwrap()
            .insert(field, wrong_type);
        assert!(
            checkpoint_drain_opened(Some(&row(&mistyped))).is_err(),
            "mistyped {field}"
        );
    }

    let mut no_start = written;
    no_start
        .get_document_mut("cursor")
        .unwrap()
        .insert("drain_started", Bson::Null);
    assert!(checkpoint_drain_opened(Some(&row(&no_start))).is_err());
}
