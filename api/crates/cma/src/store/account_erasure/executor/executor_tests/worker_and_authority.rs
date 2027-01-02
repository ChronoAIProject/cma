#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_running_receipt_completes_after_a_real_drain_with_one_evidence_line() {
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    seed(&db).await;
    let credit = cma_usage::credit_standing::CreditStandingStore::new(
        &db,
        "https://identity.example".into(),
        "fixture-sandbox-billing".into(),
    );
    let other_scope = cma_usage::credit_standing::CreditStandingStore::new(
        &db,
        "https://identity.example".into(),
        "fixture-previous-billing".into(),
    );
    let owned = credit.record_hint(OWNER, 7).await.unwrap();
    let previous = other_scope.record_hint(OWNER, 8).await.unwrap();
    let kept = credit.record_hint(OTHER, 9).await.unwrap();
    assert_eq!(credit.read(OWNER).await.unwrap(), owned);
    assert_eq!(other_scope.read(OWNER).await.unwrap(), previous);
    assert_eq!(credit.read(OTHER).await.unwrap(), kept);
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    // The public route admits the receipt; the same key replays it.
    let router = layer1_public::rest::account_deletion_router(Arc::new(
        layer2_core::account_deletion::AccountDeletionService::new(
            Arc::new(store.clone()),
            Arc::new(layer2_core::account_deletion::AvailableAccounts),
            true,
        ),
    ));
    let posted = Instant::now();
    let acknowledge = serde_json::json!({"acknowledge": "irreversible"});
    let (status, admitted) = http(&router, "POST", Some(acknowledge.clone())).await;
    assert_eq!(status, 202, "{admitted}");
    let id = AccountDeletionId(admitted["id"].as_str().unwrap().to_owned());
    let (status, replayed) = http(&router, "POST", Some(acknowledge)).await;
    assert_eq!(status, 202, "{replayed}");
    assert_eq!(replayed["id"], admitted["id"]);
    let provider = Arc::new(Provider::default());
    let erasure = worker(
        &store,
        executor(&db, provider.clone(), Arc::default())
            .await
            .with_blobs(Some(Arc::new(Objects::default())))
            .with_gateway(Some(Arc::new(Gateway::default()))),
        "replica-a",
    );
    // The worker runs inside a span; the evidence line must still be a root.
    let completed = drive(&erasure, &store, &id, Duration::from_secs(420), |receipt| {
        receipt.status != AccountDeletionStatus::Running
    })
    .instrument(tracing::info_span!("erasure_worker_tick"))
    .await;
    assert_eq!(
        completed.status,
        AccountDeletionStatus::Completed,
        "{:?}",
        completed.block
    );
    let completed_at = completed.completed_at.clone().unwrap();
    // The first terminal GET for the same receipt, within 180 s of the 202.
    let (status, terminal) = http(&router, "GET", None).await;
    assert_eq!(status, 200, "{terminal}");
    assert_eq!(terminal["id"], admitted["id"]);
    assert_eq!(terminal["status"], "completed");
    assert_eq!(terminal["completed_at"], completed_at.as_str());
    let steps: Vec<ErasureStep> = serde_json::from_value(serde_json::Value::Array(
        terminal["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["step"].clone())
            .collect(),
    ))
    .unwrap();
    assert_eq!(steps, layer2_core::account_deletion::ERASURE_ORDER.to_vec());
    assert!(
        posted.elapsed() < Duration::from_secs(180),
        "{:?}",
        posted.elapsed()
    );
    // Every catalog collection was checked and none holds an owner row.
    let residue = completed.residue.clone().unwrap();
    let names: BTreeSet<_> = catalog::ERASURE
        .iter()
        .map(|entry| entry.collection.to_owned())
        .collect();
    assert!(names.len() >= 148);
    assert_eq!(
        residue.records.keys().cloned().collect::<BTreeSet<_>>(),
        names
    );
    assert!(residue.records.values().all(|count| *count == 0));
    assert_eq!(residue.keys.remaining, 0);
    let empty_at = residue.keys.empty_at.clone().unwrap();
    assert!(
        empty_at < completed_at,
        "{empty_at} must precede {completed_at}"
    );
    // The provider was read although no key ID was ever known.
    assert!(provider.reads.load(Ordering::SeqCst) > 0);
    // The owner's records are erased and the other owner's are kept.
    for (collection, id) in [
        ("sandboxes", "sbx_owned"),
        ("agents", "agt_owned"),
        ("agent_log", "log_owned"),
    ] {
        assert!(!present(&db, collection, id).await, "{collection}/{id}");
    }
    for (collection, id) in [
        ("sandboxes", "sbx_other"),
        ("agents", "agt_other"),
        ("agent_log", "log_other"),
    ] {
        assert!(present(&db, collection, id).await, "{collection}/{id}");
    }
    // Standing belongs to the payer across all previously configured scopes.
    assert_eq!(credit.read(OWNER).await.unwrap(), Default::default());
    assert_eq!(other_scope.read(OWNER).await.unwrap(), Default::default());
    assert_eq!(credit.read(OTHER).await.unwrap(), kept);
    // The identity-bearing progress row went with the completing transaction.
    assert!(!present(&db, PROGRESS, id.as_str()).await);
    let evidence = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(evidence.get_bool("published").unwrap());
    assert_eq!(evidence.get_str("committed_at").unwrap(), completed_at);
    // The commit emits one root evidence line in the expected field order.
    let published = lines.drain_lines();
    assert_eq!(published.len(), 1, "{published:?}");
    let (target, root, line) = published[0].clone();
    assert_eq!(target, "account_erasure");
    assert!(root, "the evidence line must not inherit the worker span");
    let field = |name: &str| -> String {
        line.split(' ')
            .find_map(|part| part.strip_prefix(&format!("{name}=")))
            .unwrap()
            .to_owned()
    };
    let millis = |name: &str| field(name).parse::<i64>().unwrap();
    let scope = serde_json::to_string(&["sbx_owned"]).unwrap();
    use sha2::Digest as _;
    let digest = format!("{:x}", sha2::Sha256::digest(scope.as_bytes()));
    let expected = format!(
        "account_erasure_transaction_drain_committed receipt_id={} sandbox_ids_sha256={digest} started_at_ms={} deadline_at_ms={} deadline_reached_at_ms={} qualified_minimum_ms={} fence_recheck_new_rows=0 committed_at={completed_at}",
        id.as_str(),
        millis("started_at_ms"),
        millis("deadline_at_ms"),
        millis("deadline_reached_at_ms"),
        millis("qualified_minimum_ms"),
    );
    assert_eq!(line, expected);
    assert!(millis("qualified_minimum_ms") >= 120_000);
    assert_eq!(
        millis("deadline_at_ms") - millis("started_at_ms"),
        millis("qualified_minimum_ms")
    );
    assert!(millis("deadline_reached_at_ms") >= millis("deadline_at_ms"));
    // Print the committed audit line and receipt timestamps with --nocapture.
    println!("evidence-line target={target} root={root} {line}");
    println!(
        "evidence-receipt completed_at={completed_at} empty_at={empty_at} catalog_names={}",
        residue.records.len()
    );
    // A published row is never printed again; a lost claim replays the identical line.
    publish_unpublished(&db).await;
    assert_eq!(lines.drain_lines().len(), 1);
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"published": false, "claim": null}},
        )
        .await
        .unwrap();
    publish_unpublished(&db).await;
    let replayed = lines.drain_lines();
    assert_eq!(replayed.len(), 2);
    assert_eq!(replayed[1], replayed[0]);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_absent_or_foreign_qualification_blocks_before_any_record_is_erased() {
    for deployment in [None, Some("another-deployment")] {
        let db = database().await;
        seed(&db).await;
        if let Some(deployment) = deployment {
            qualify(&db, deployment).await;
        }
        let store = MongoAccountDeletionStore::open(&db).await.unwrap();
        let id = receipt(&store, "unqualified").await;
        let erasure = worker(
            &store,
            executor(&db, Arc::default(), Arc::default()).await,
            "replica-a",
        );
        let blocked = drive(&erasure, &store, &id, Duration::from_secs(60), |receipt| {
            receipt.status != AccountDeletionStatus::Running
        })
        .await;
        assert_eq!(blocked.status, AccountDeletionStatus::Blocked);
        assert_eq!(blocked.step, ErasureStep::EraseRecords);
        assert_eq!(
            blocked.block,
            Some(ErasureBlock::CohortInterventionRequired {
                reason: "transaction_drain_qualification_required".into()
            })
        );
        for (collection, row) in [
            ("sandboxes", "sbx_owned"),
            ("agents", "agt_owned"),
            ("agent_log", "log_owned"),
        ] {
            assert!(present(&db, collection, row).await, "{collection}/{row}");
        }
        db.drop().await.unwrap();
    }
}

/// Selected by `store::isolation::tests::real_erasure_lifetime_denial_blocks_instead_of_reading_as_absent`
/// on the authenticated replica set, where a denied read is a real code-13 refusal.
pub(crate) async fn verify_lifetime_denial() {
    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let db = mongodb::Client::with_uri_str(&uri)
        .await
        .unwrap()
        .database(&format!(
            "erasure_lifetime_{}",
            uuid::Uuid::new_v4().simple()
        ));
    qualify(&db, DEPLOYMENT).await;
    let password = uuid::Uuid::new_v4().simple().to_string();
    db.run_command(doc! {
        "createUser": "least-privilege", "pwd": &password,
        "roles": [{"role": "readWrite", "db": db.name()}],
    })
    .await
    .unwrap();
    let mut client = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    client.credential = Some(
        mongodb::options::Credential::builder()
            .username("least-privilege".to_owned())
            .password(password)
            .source(db.name().to_owned())
            .build(),
    );
    let limited = mongodb::Client::with_options(client)
        .unwrap()
        .database(db.name());
    // The same record is readable to the limited credential; only the live read fails.
    assert!(present(&limited, QUALIFICATIONS, "current").await);
    let failure = records::qualify(&executor(&limited, Arc::default(), Arc::default()).await)
        .await
        .unwrap_err();
    assert_eq!(
        failure,
        ErasureFailure::Blocked {
            reason: ErasureBlock::CohortInterventionRequired {
                reason: "transaction_lifetime_unobservable".into()
            }
        }
    );
    // The full credential reads the live lifetime and is qualified.
    let (_, identity) = records::qualify(&executor(&db, Arc::default(), Arc::default()).await)
        .await
        .unwrap();
    assert_eq!(identity.record.unwrap().evidence_sha256, "a".repeat(64));
    assert_eq!(identity.effective_bound_secs, 120);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_mint_without_a_returned_key_id_is_never_proved_absent_by_known_ids() {
    let db = database().await;
    seed(&db).await;
    let provider = Arc::new(Provider::default());
    let runtime = Arc::new(Runtime::default());
    let erasure = executor(&db, provider.clone(), runtime.clone()).await;
    use layer2_core::sandbox::store::SandboxStore as _;
    let read = || async {
        let sandbox = erasure
            .sandboxes
            .get_sandbox(&layer2_core::SandboxId("sbx_owned".into()))
            .await
            .unwrap()
            .unwrap();
        homes::sandbox_released(
            &erasure,
            &SubjectId::new(OWNER),
            &sandbox,
            &Retained::default(),
        )
        .await
    };
    // No retained identity and an empty inventory: absence is read, not assumed.
    assert_eq!(read().await, Ok(true));
    let reads = provider.reads.load(Ordering::SeqCst);
    assert!(reads > 0);
    // A production-written Mint that never returned its key ID matches the
    // owner's complete inventory by its nested operation, with no known key ID.
    put(
        &db,
        "sandbox_credential_issuance",
        issuance("sbx_owned", OWNER, MINT),
    )
    .await;
    assert_eq!(
        read().await,
        Ok(true),
        "a clean canonical Mint clears the gate"
    );
    provider.issued.lock().unwrap().push(IssuedKey {
        id: "key-from-mint".into(),
        operation: MINT.into(),
    });
    assert_eq!(read().await, Ok(false));
    provider.issued.lock().unwrap().clear();
    assert_eq!(read().await, Ok(true));
    // A record for another owner or Sandbox is not this Sandbox's proof.
    for (sandbox, owner) in [("sbx_owned", OTHER), ("sbx_other", OWNER)] {
        let mut foreign = issuance(sandbox, owner, MINT);
        foreign.insert("_id", "sbx_owned");
        db.collection::<Document>("sandbox_credential_issuance")
            .replace_one(doc! {"_id": "sbx_owned"}, foreign)
            .await
            .unwrap();
        assert_eq!(read().await, Ok(false), "{sandbox}/{owner}");
    }
    db.collection::<Document>("sandbox_credential_issuance")
        .replace_one(
            doc! {"_id": "sbx_owned"},
            issuance("sbx_owned", OWNER, MINT),
        )
        .await
        .unwrap();
    // A corrupt record is missing proof, never an empty one.
    db.collection::<Document>("sandbox_credential_issuance")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$unset": {"record.operation_id": ""}},
        )
        .await
        .unwrap();
    assert_eq!(read().await, Ok(false));
    db.collection::<Document>("sandbox_credential_issuance")
        .replace_one(
            doc! {"_id": "sbx_owned"},
            issuance("sbx_owned", OWNER, MINT),
        )
        .await
        .unwrap();
    assert_eq!(read().await, Ok(true));
    // A previously observed exact key ID is checked against the raw inventory.
    db.collection::<Document>("sandbox_credential_issuance")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$set": {"late_provider_key_id": "late-key"}},
        )
        .await
        .unwrap();
    provider.active.lock().unwrap().insert("late-key".into());
    assert_eq!(read().await, Ok(false));
    provider.active.lock().unwrap().clear();
    assert_eq!(read().await, Ok(true));
    // A Mint marker without readable intent is missing proof.
    db.collection::<Document>("sandbox_credential_issuance")
        .delete_one(doc! {"_id": "sbx_owned"})
        .await
        .unwrap();
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$set": {"credential_issuance_fence": 1_i64}},
        )
        .await
        .unwrap();
    let reads_before_missing_proof = provider.reads.load(Ordering::SeqCst);
    assert_eq!(read().await, Ok(false));
    assert_eq!(
        provider.reads.load(Ordering::SeqCst),
        reads_before_missing_proof,
        "a missing Mint never authorizes a provider inventory read",
    );
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$unset": {"credential_issuance_fence": ""}},
        )
        .await
        .unwrap();
    // A live runtime or an unavailable provider never reads as released.
    runtime.live.lock().unwrap().insert("sbx_owned".into());
    assert_eq!(read().await, Ok(false));
    runtime.live.lock().unwrap().clear();
    provider.down.store(true, Ordering::SeqCst);
    assert_eq!(read().await, Err(unavailable()));
    db.drop().await.unwrap();
}

pub(super) async fn event_count(db: &Database, id: &AccountDeletionId) -> u64 {
    db.collection::<Document>("account_deletion_events")
        .count_documents(doc! {"deletion_id": id.as_str()})
        .await
        .unwrap()
}

/// A receipt moved directly to `step`, as an earlier worker would have left it.
pub(super) async fn at_step(
    db: &Database,
    store: &MongoAccountDeletionStore,
    step: &str,
) -> AccountDeletion {
    let id = receipt(store, step).await;
    db.collection::<Document>("account_deletions")
        .update_one(doc! {"_id": id.as_str()}, doc! {"$set": {"step": step}})
        .await
        .unwrap();
    store.get(&id).await.unwrap().unwrap()
}

/// The inventory and progress a pending outcome hands back, applied to the
/// receipt as the worker's commit would.
fn resumed(deletion: &mut AccountDeletion, outcome: StepOutcome) -> checkpoint::Checkpoint {
    match outcome {
        StepOutcome::Progressed {
            inventory,
            checkpoint: Some(checkpoint),
            ..
        } => {
            deletion.inventory = inventory;
            checkpoint::Checkpoint::decode(&checkpoint.0).unwrap()
        }
        other => panic!("expected pending progress, got {other:?}"),
    }
}

/// The cursor a pending outcome hands back, proving whether the engine ran.
fn handed_back(outcome: StepOutcome) -> checkpoint::Checkpoint {
    match outcome {
        StepOutcome::Progressed {
            checkpoint: Some(checkpoint),
            ..
        } => checkpoint::Checkpoint::decode(&checkpoint.0).unwrap(),
        other => panic!("expected pending progress, got {other:?}"),
    }
}
