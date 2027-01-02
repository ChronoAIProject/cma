#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_pre_purge_gate_rechecks_the_second_sandbox_before_any_record_page() {
    let db = database().await;
    seed(&db).await;
    sandbox(&db, OWNER, "sbx_second").await;
    put(
        &db,
        "agents",
        doc! {"_id": "agt_second", "sandbox_id": "sbx_second", "owner": OWNER, "creation_key": "second"},
    )
    .await;
    put(
        &db,
        "agent_log",
        doc! {"_id": "log_second", "agent_id": "agt_second"},
    )
    .await;
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let deletion = at_step(&db, &store, "erase_records").await;
    let owner = SubjectId::new(OWNER);
    let provider = Arc::new(Provider::default());
    let runtime = Arc::new(Runtime::default());
    let erasure = executor(&db, provider.clone(), runtime.clone()).await;
    let intact = || async {
        for (collection, id) in [
            ("sandboxes", "sbx_second"),
            ("agent_log", "log_owned"),
            ("agent_log", "log_second"),
        ] {
            assert!(present(&db, collection, id).await, "{collection}/{id}");
        }
    };
    let intents = db.collection::<Document>("sandbox_credential_issuance");
    let sandboxes = db.collection::<Document>("sandboxes");
    // A clear second Sandbox cannot erase the first one's release refusal.
    runtime.live.lock().unwrap().insert("sbx_owned".into());
    let first_held = handed_back(
        records::run(&erasure, &deletion, &owner, checkpoint::Checkpoint::default())
            .await
            .unwrap(),
    );
    assert!(first_held.cursor.drain_started.is_none());
    assert!(first_held.counts.is_empty());
    intact().await;
    runtime.live.lock().unwrap().clear();
    // Each fault sits only on the second Sandbox, so a first-only scan passes it.
    for fault in [
        "runtime",
        "unknown_mint",
        "late_key",
        "marker_without_intent",
    ] {
        match fault {
            "runtime" => {
                runtime.live.lock().unwrap().insert("sbx_second".into());
            }
            "unknown_mint" => {
                put(
                    &db,
                    "sandbox_credential_issuance",
                    issuance("sbx_second", OWNER, MINT),
                )
                .await;
                provider.issued.lock().unwrap().push(IssuedKey {
                    id: "unreturned".into(),
                    operation: MINT.into(),
                });
            }
            "late_key" => {
                let mut late = issuance("sbx_second", OWNER, MINT);
                late.insert("late_provider_key_id", "late-second");
                put(&db, "sandbox_credential_issuance", late).await;
                provider.active.lock().unwrap().insert("late-second".into());
            }
            _ => {
                sandboxes
                    .update_one(
                        doc! {"_id": "sbx_second"},
                        doc! {"$set": {"credential_issuance_fence": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
        }
        let outcome = records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default(),
        )
        .await
        .unwrap();
        // The engine never ran: no drain window opened and no row was touched.
        let progress = handed_back(outcome);
        assert!(progress.cursor.drain_started.is_none(), "{fault}");
        assert!(progress.counts.is_empty(), "{fault}");
        intact().await;
        // Custody that the gate relies on survives the refusal.
        if fault != "runtime" && fault != "marker_without_intent" {
            assert!(present(&db, "sandbox_credential_issuance", "sbx_second").await);
        }
        runtime.live.lock().unwrap().clear();
        provider.issued.lock().unwrap().clear();
        provider.active.lock().unwrap().clear();
        intents.delete_many(doc! {}).await.unwrap();
        sandboxes
            .update_one(
                doc! {"_id": "sbx_second"},
                doc! {"$unset": {"credential_issuance_fence": ""}},
            )
            .await
            .unwrap();
    }
    // An orphaned native resource of the scope holds every page.
    runtime
        .native
        .lock()
        .unwrap()
        .push("pod:orphan-of-second".into());
    let progress = handed_back(
        records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default(),
        )
        .await
        .unwrap(),
    );
    assert!(progress.cursor.drain_started.is_none());
    intact().await;
    runtime.native.lock().unwrap().clear();
    // A census that cannot attribute a child keeps every page pending.
    runtime.native_down.store(true, Ordering::SeqCst);
    assert_eq!(
        records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default(),
        )
        .await
        .unwrap_err(),
        unavailable()
    );
    intact().await;
    runtime.native_down.store(false, Ordering::SeqCst);
    // An unreadable provider is a retry at this step, never a pass.
    provider.down.store(true, Ordering::SeqCst);
    assert_eq!(
        records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default()
        )
        .await
        .unwrap_err(),
        unavailable()
    );
    intact().await;
    provider.down.store(false, Ordering::SeqCst);
    // With every authority clean, the first run makes the retained identities
    // durable without erasing; the next runs the qualified engine and opens the drain.
    let mut deletion = deletion.clone();
    let first = records::run(
        &erasure,
        &deletion,
        &owner,
        checkpoint::Checkpoint::default(),
    )
    .await
    .unwrap();
    let retained = resumed(&mut deletion, first);
    assert!(retained.cursor.drain_started.is_none());
    assert!(deletion
        .inventory
        .sandboxes
        .contains(&"sbx_second".to_owned()));
    intact().await;

    // The receipt already knows the volume ID, but it has yet to save the attachment.
    let second = doc! {"_id":"sbx_second"};
    let row = sandboxes.find_one(second.clone()).await.unwrap().unwrap();
    let mut second_sandbox = crate::store::sandboxes::read_sandbox(&row).unwrap();
    let mut home = layer2_core::sandbox::SandboxHome::reserve(
        &second_sandbox.id,
        layer3_adapter::HomeVolumePolicy {
            mode: layer3_adapter::HomeVolumeMode::LegacySnapshot,
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
    ).unwrap();
    let volume = home.request.volume_id.clone();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        volume_id: volume.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "fixture-generation".into(),
        native_authority: None,
    }).unwrap();
    home.released = true;
    deletion.inventory.homes.push(volume.clone());
    second_sandbox.lifecycle.home = Some(Box::new(home));
    sandboxes.replace_one(
        second,
        crate::store::sandboxes::sandbox_document(&second_sandbox, 0).unwrap(),
    ).await.unwrap();
    let before = deletion.inventory.clone();
    let home_only = records::run(&erasure, &deletion, &owner, retained)
        .await
        .unwrap();
    assert!(matches!(&home_only, StepOutcome::Progressed { retry_after, .. } if retry_after.is_zero()));
    let retained = resumed(&mut deletion, home_only);
    assert_eq!(deletion.inventory, before);
    assert!(retained.homes.iter().any(|home| home.request.volume_id == volume));
    assert!(retained.cursor.drain_started.is_none());
    intact().await;

    // The receipt already knows both Sandboxes. A single newly observed Mint
    // still needs a checkpoint write before the qualified engine opens a drain.
    put(
        &db,
        "sandbox_credential_issuance",
        issuance("sbx_second", OWNER, MINT),
    )
    .await;
    let mint_only = records::run(&erasure, &deletion, &owner, retained)
        .await
        .unwrap();
    assert!(matches!(&mint_only, StepOutcome::Progressed { retry_after, .. } if retry_after.is_zero()));
    let before = deletion.inventory.clone();
    let retained = resumed(&mut deletion, mint_only);
    assert_eq!(deletion.inventory, before);
    assert!(retained.mint_operations.iter().any(|operation| operation == MINT));
    assert!(retained.cursor.drain_started.is_none());
    intact().await;
    let opened = handed_back(
        records::run(&erasure, &deletion, &owner, retained)
            .await
            .unwrap(),
    );
    assert!(opened.cursor.drain_started.is_some());
    assert_eq!(
        opened.qualification.as_ref().unwrap().effective_bound_secs,
        120
    );
    // A provider change before the next page is seen fresh: no further engine call.
    runtime.live.lock().unwrap().insert("sbx_second".into());
    let held = handed_back(
        records::run(&erasure, &deletion, &owner, opened)
            .await
            .unwrap(),
    );
    assert!(held.cursor.drain_started.is_some());
    intact().await;
    db.drop().await.unwrap();
}

/// Document objects under owner prefixes, listed one key per page.
#[derive(Default)]
struct Objects {
    keys: Mutex<BTreeSet<String>>,
    unsupported: AtomicBool,
    unlistable: AtomicBool,
}

#[async_trait::async_trait]
impl DocumentBlobMaintenance for Objects {
    async fn delete(
        &self,
        key: &str,
    ) -> Result<
        layer2_core::document_artifacts::BlobDeletion,
        layer2_core::document_artifacts::BlobMaintenanceError,
    > {
        self.keys.lock().unwrap().remove(key);
        Ok(layer2_core::document_artifacts::BlobDeletion::Deleted)
    }
    async fn list(
        &self,
        prefix: &str,
        cursor: Option<&str>,
    ) -> Result<
        layer2_core::document_artifacts::BlobPage,
        layer2_core::document_artifacts::BlobMaintenanceError,
    > {
        if self.unlistable.load(Ordering::SeqCst) {
            return Err(layer2_core::document_artifacts::DocumentError::Unavailable.into());
        }
        let keys = self.keys.lock().unwrap();
        let mut matching = keys.iter().filter(|key| {
            key.starts_with(prefix) && cursor.is_none_or(|after| key.as_str() > after)
        });
        let first = matching.next().cloned();
        let next = matching.next().map(|_| first.clone().unwrap());
        Ok(layer2_core::document_artifacts::BlobPage {
            keys: first.into_iter().collect(),
            next,
        })
    }
    fn deletion_supported(&self) -> bool {
        !self.unsupported.load(Ordering::SeqCst)
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn objects_are_deleted_by_returned_key_and_relisted_until_a_complete_empty_listing() {
    let db = database().await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let deletion = at_step(&db, &store, "erase_objects").await;
    let owner = SubjectId::new(OWNER);
    let prefix = objects::object_prefix(&owner);
    let foreign = format!(
        "{}doc_b/source.md",
        objects::object_prefix(&SubjectId::new(OTHER))
    );
    let objects = Arc::new(Objects::default());
    objects.keys.lock().unwrap().extend([
        format!("{prefix}doc_a/one.md"),
        format!("{prefix}doc_a/two.md"),
        foreign.clone(),
    ]);
    let sandboxes = MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap();
    let erasure = ErasureExecutor::new(
        db.clone(),
        Arc::new(sandboxes),
        Arc::new(Runtime::default()),
        Arc::new(Provider::default()),
        options(),
        DEPLOYMENT.into(),
    )
    .with_blobs(Some(objects.clone()));
    // Refused deletion while an owner object exists is a typed block.
    objects.unsupported.store(true, Ordering::SeqCst);
    assert_eq!(
        objects::erase_objects(&erasure, &deletion, &owner)
            .await
            .unwrap_err(),
        ErasureFailure::Blocked {
            reason: ErasureBlock::ObjectStoreRefused {
                reason: ErasureFailureCode::Unsupported
            }
        }
    );
    objects.unsupported.store(false, Ordering::SeqCst);
    // One returned page is deleted per run; only a fresh empty listing completes.
    for remaining in [1, 0] {
        assert!(matches!(
            objects::erase_objects(&erasure, &deletion, &owner)
                .await
                .unwrap(),
            StepOutcome::Progressed { .. }
        ));
        let owned = objects
            .keys
            .lock()
            .unwrap()
            .iter()
            .filter(|key| key.starts_with(&prefix))
            .count();
        assert_eq!(owned, remaining);
    }
    // A failed final listing keeps the step open.
    objects.unlistable.store(true, Ordering::SeqCst);
    assert_eq!(
        objects::erase_objects(&erasure, &deletion, &owner)
            .await
            .unwrap_err(),
        unavailable()
    );
    objects.unlistable.store(false, Ordering::SeqCst);
    assert!(matches!(
        objects::erase_objects(&erasure, &deletion, &owner)
            .await
            .unwrap(),
        StepOutcome::Inventoried { .. }
    ));
    assert!(objects.keys.lock().unwrap().contains(&foreign));
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_live_publication_claim_is_exclusive_and_a_stale_one_recovers() {
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    // Nothing is published before a completing transaction commits a row.
    publish_unpublished(&db).await;
    assert!(lines.drain_lines().is_empty());
    let evidence = r#"{"receipt_id":"acd_55555555555555555555555555555555","sandbox_ids_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","started_at_ms":1000,"deadline_at_ms":121000,"deadline_reached_at_ms":121500,"qualified_minimum_ms":120000,"fence_recheck_new_rows":0}"#;
    let live = mongodb::bson::DateTime::now();
    db.collection::<Document>(crate::store::account_deletions::RECORDS)
        .insert_one(evidence::tests::receipt_fixture(
            "acd_55555555555555555555555555555555",
            "2026-12-04T00:02:03Z",
        ))
        .await
        .unwrap();
    put(
        &db,
        DRAIN_EVIDENCE,
        doc! {"_id": "acd_55555555555555555555555555555555", "evidence": evidence, "committed_at": "2026-12-04T00:02:03Z", "published": false, "claim": {"token": "crashed-publisher", "at": live}},
    )
    .await;
    publish_unpublished(&db).await;
    assert!(
        lines.drain_lines().is_empty(),
        "a live claim excludes other publishers"
    );
    let stale = mongodb::bson::DateTime::from_millis(live.timestamp_millis() - 61_000);
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": "acd_55555555555555555555555555555555"},
            doc! {"$set": {"claim.at": stale}},
        )
        .await
        .unwrap();
    publish_unpublished(&db).await;
    let published = lines.drain_lines();
    assert_eq!(published.len(), 1);
    assert_eq!(
        published[0].2,
        "account_erasure_transaction_drain_committed receipt_id=acd_55555555555555555555555555555555 sandbox_ids_sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa started_at_ms=1000 deadline_at_ms=121000 deadline_reached_at_ms=121500 qualified_minimum_ms=120000 fence_recheck_new_rows=0 committed_at=2026-12-04T00:02:03Z"
    );
    let row = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .find_one(doc! {"_id": "acd_55555555555555555555555555555555"})
        .await
        .unwrap()
        .unwrap();
    assert!(row.get_bool("published").unwrap());
    // The superseded claim cannot acknowledge, and a published row is never reprinted.
    let acknowledged = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": "acd_55555555555555555555555555555555", "claim.token": "crashed-publisher"},
            doc! {"$set": {"published": true}},
        )
        .await
        .unwrap();
    assert_eq!(acknowledged.matched_count, 0);
    publish_unpublished(&db).await;
    assert_eq!(lines.drain_lines().len(), 1);
    db.drop().await.unwrap();
}

/// Run the supervised publisher until a new evidence line appears.
async fn publish_until_a_line(db: &Database, lines: &Lines, before: usize) {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let publisher = publish_until(db, Duration::from_millis(500), async {
        let _ = stopped.await;
    });
    let watcher = async {
        let deadline = Instant::now() + Duration::from_secs(30);
        while lines.drain_lines().len() == before {
            assert!(
                Instant::now() < deadline,
                "the idle publisher never retried"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        stop.send(()).unwrap();
    };
    tokio::join!(publisher, watcher);
}
