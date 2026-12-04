#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_idle_worker_publishes_a_sole_abandoned_row_once_its_claim_expires() {
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    // The row a real completing transaction wrote, left claimed by a process
    // that restarted inside the claim window.
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let (id, completed_at) = completed_receipt(&db, &store).await;
    let claimed = |token: &str| {
        let at = mongodb::bson::DateTime::from_millis(
            mongodb::bson::DateTime::now().timestamp_millis() - 55_000,
        );
        doc! {"token": token, "at": at}
    };
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"claim": claimed("crashed-before-emit")}},
        )
        .await
        .unwrap();
    publish_unpublished(&db).await;
    assert!(
        lines.drain_lines().is_empty(),
        "the claim is still live at restart"
    );
    // No other receipt completes and nothing restarts: the idle retry publishes.
    publish_until_a_line(&db, &lines, 0).await;
    let first = lines.drain_lines();
    assert_eq!(first.len(), 1);
    assert!(first[0].2.contains(&format!("receipt_id={}", id.as_str())));
    assert!(first[0]
        .2
        .ends_with(&format!("committed_at={completed_at}")));
    // A crash after emit and before acknowledgement replays identical fields.
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"published": false, "claim": claimed("crashed-after-emit")}},
        )
        .await
        .unwrap();
    publish_until_a_line(&db, &lines, 1).await;
    let replayed = lines.drain_lines();
    assert_eq!(replayed.len(), 2);
    assert_eq!(replayed[1], replayed[0]);
    // The abandoned claim cannot acknowledge the reclaimed row.
    let stale_ack = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str(), "claim.token": "crashed-after-emit"},
            doc! {"$set": {"published": false}},
        )
        .await
        .unwrap();
    assert_eq!(stale_ack.matched_count, 0);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_qualification_binds_database_cohort_evidence_and_live_lifetime() {
    let db = database().await;
    let erasure = executor(&db, Arc::default(), Arc::default()).await;
    let qualifications = db.collection::<Document>(QUALIFICATIONS);
    let valid = doc! {
        "_id": "current", "evidence_sha256": "a".repeat(64),
        "deployment_id": DEPLOYMENT, "database": db.name(),
        "writer_cohort": format!("{DEPLOYMENT}/{}", db.name()),
        "qualified_lifetime_secs": 60_i64, "finality_secs": 120_i64,
    };
    let required = ErasureFailure::Blocked {
        reason: ErasureBlock::CohortInterventionRequired {
            reason: "transaction_drain_qualification_required".into(),
        },
    };
    let exceeded = ErasureFailure::Blocked {
        reason: ErasureBlock::CohortInterventionRequired {
            reason: "transaction_lifetime_exceeds_qualification".into(),
        },
    };
    for (field, value, expected) in [
        (
            "database",
            mongodb::bson::Bson::from("another_database"),
            &required,
        ),
        (
            "writer_cohort",
            mongodb::bson::Bson::from(format!("{DEPLOYMENT}/another")),
            &required,
        ),
        (
            "evidence_sha256",
            mongodb::bson::Bson::from("A".repeat(64)),
            &required,
        ),
        (
            "evidence_sha256",
            mongodb::bson::Bson::from("a".repeat(63)),
            &required,
        ),
        (
            "unexpected_field",
            mongodb::bson::Bson::from(true),
            &required,
        ),
        // The live server lifetime (60 s) exceeds a 59 s qualification.
        (
            "qualified_lifetime_secs",
            mongodb::bson::Bson::Int64(59),
            &exceeded,
        ),
    ] {
        let mut record = valid.clone();
        record.insert(field, value.clone());
        qualifications.delete_many(doc! {}).await.unwrap();
        qualifications.insert_one(record).await.unwrap();
        assert_eq!(
            &records::qualify(&erasure).await.unwrap_err(),
            expected,
            "{field}={value}"
        );
    }
    qualifications.delete_many(doc! {}).await.unwrap();
    qualifications.insert_one(valid).await.unwrap();
    let (_, identity) = records::qualify(&erasure).await.unwrap();
    assert_eq!(identity.effective_bound_secs, 120);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_final_count_follows_an_empty_page_continuation_to_the_ninth_sandbox() {
    let db = database().await;
    let owner = SubjectId::new(OWNER);
    let inventory = ErasureInventory {
        sandboxes: (1..=9).map(|n| format!("sbx_{n}")).collect(),
        ..ErasureInventory::default()
    };
    // Only the ninth Sandbox's range holds a linked Agent, with no owner match.
    put(
        &db,
        "agents",
        doc! {"_id": "agt_ninth", "sandbox_id": "sbx_9"},
    )
    .await;
    super::super::indexes::ensure(&db).await.unwrap();
    let contexts = context::load_cohort(
        &db,
        &[Target {
            subject: &owner,
            inventory: &inventory,
        }],
    )
    .await
    .unwrap();
    let entry = catalog::ERASURE
        .iter()
        .find(|entry| entry.collection == "agents")
        .unwrap();
    // Eight empty ranges end the first page with a continuation, not completion.
    let first = super::super::indexed::page(&db, entry, &contexts, None, None)
        .await
        .unwrap();
    assert!(first.rows.is_empty() && !first.complete && first.selector.is_some());
    assert_eq!(residue::owner_rows(&db, entry, &contexts).await.unwrap(), 1);
    db.collection::<Document>("agents")
        .delete_one(doc! {"_id": "agt_ninth"})
        .await
        .unwrap();
    assert_eq!(residue::owner_rows(&db, entry, &contexts).await.unwrap(), 0);
    db.drop().await.unwrap();
}

/// An Event Gateway whose owner records the test controls.
#[derive(Default)]
struct Gateway {
    connections: AtomicUsize,
    down: AtomicBool,
}

#[async_trait::async_trait]
impl GatewayResidue for Gateway {
    async fn owner_records(&self, _: &SubjectId) -> Result<u64, String> {
        if self.down.load(Ordering::SeqCst) {
            return Err("gateway unavailable".into());
        }
        Ok(self.connections.load(Ordering::SeqCst) as u64)
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn final_verification_reads_every_authority_over_the_accumulated_scope() {
    let db = database().await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let mut deletion = at_step(&db, &store, "verify_no_residue").await;
    // EraseRecords already erased the request's own owner-keyed admission fence.
    db.collection::<Document>("sandbox_admissions")
        .delete_many(doc! {})
        .await
        .unwrap();
    // A Sandbox discovered after the original census joins the scope.
    deletion.inventory.sandboxes.push("sbx_late".into());
    let reached = mongodb::bson::DateTime::now().timestamp_millis() - 1_000;
    let checkpoint = checkpoint::Checkpoint {
        sandbox_ids: vec!["sbx_original".into()],
        drain: Some(super::super::DrainReceipt {
            started_at_ms: reached - 120_000,
            deadline_at_ms: reached,
            reached_at_ms: reached,
            qualified_ms: 120_000,
        }),
        ..checkpoint::Checkpoint::default()
    };
    let owner = SubjectId::new(OWNER);
    let runtime = Arc::new(Runtime::default());
    let gateway = Arc::new(Gateway::default());
    let objects = Arc::new(Objects::default());
    let erasure = executor(&db, Arc::default(), runtime.clone())
        .await
        .with_gateway(Some(gateway.clone()))
        .with_blobs(Some(objects.clone()));
    let verify = |checkpoint: checkpoint::Checkpoint| {
        let (erasure, deletion, owner) = (&erasure, &deletion, &owner);
        async move { residue::run(erasure, deletion, owner, &checkpoint).await }
    };
    let blocked = |outcome: Result<StepOutcome, ErasureFailure>| match outcome {
        Ok(StepOutcome::Verified {
            residue,
            checkpoint: None,
        }) if !residue.is_zero() => residue,
        other => panic!("expected a residue block, got {other:?}"),
    };
    // A runtime of the late Sandbox survives: a typed residue, never a defer.
    runtime.live.lock().unwrap().insert("sbx_late".into());
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).homes,
        vec!["runtime:sbx_late".to_owned()]
    );
    runtime.live.lock().unwrap().clear();
    // An orphaned Claim, Pod and PVC with no Home receipt are typed residue.
    *runtime.native.lock().unwrap() = vec![
        "claim:orphan".to_owned(),
        "pod:orphan-0".to_owned(),
        "pvc:home-orphan".to_owned(),
    ];
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).homes,
        vec!["claim:orphan", "pod:orphan-0", "pvc:home-orphan"]
    );
    runtime.native.lock().unwrap().clear();
    runtime.native_down.store(true, Ordering::SeqCst);
    assert_eq!(verify(checkpoint.clone()).await.unwrap_err(), unavailable());
    runtime.native_down.store(false, Ordering::SeqCst);
    // A detached Gateway connection survives after AM's local rows are clean.
    gateway.connections.store(1, Ordering::SeqCst);
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).records[super::gateway::CONNECTIONS],
        1
    );
    gateway.connections.store(0, Ordering::SeqCst);
    // A failed Gateway read is unknown: the step stays pending.
    gateway.down.store(true, Ordering::SeqCst);
    assert_eq!(verify(checkpoint.clone()).await.unwrap_err(), unavailable());
    gateway.down.store(false, Ordering::SeqCst);
    // An object left under the owner prefix is a typed residue.
    objects
        .keys
        .lock()
        .unwrap()
        .insert(format!("{}doc_a/one.md", objects::object_prefix(&owner)));
    assert_eq!(blocked(verify(checkpoint.clone()).await).objects, 1);
    objects.keys.lock().unwrap().clear();
    // Without a configured object store nothing proves historical objects
    // absent: the receipt stays pending.
    let no_store = executor(&db, Arc::default(), runtime.clone())
        .await
        .with_gateway(Some(gateway.clone()));
    assert_eq!(
        residue::run(&no_store, &deletion, &owner, &checkpoint)
            .await
            .unwrap_err(),
        unavailable()
    );
    // Every authority read and clean: the completion evidence is produced.
    match verify(checkpoint.clone()).await.unwrap() {
        StepOutcome::Verified {
            residue,
            checkpoint: Some(_),
        } => assert!(residue.is_zero()),
        other => panic!("expected completion evidence, got {other:?}"),
    }
    // A provider binding the owner still holds is residue even when the
    // Gateway reports nothing.
    put(
        &db,
        "provider_bindings",
        doc! {"_id": "bnd_detached", "record": {"owner": OWNER}},
    )
    .await;
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).records["provider_bindings"],
        1
    );
    db.collection::<Document>("provider_bindings")
        .delete_one(doc! {"_id": "bnd_detached"})
        .await
        .unwrap();
    // A detached binding conversation, written by the production serializer
    // with its binding already gone, is found through conversation history and
    // blocks until it is erased; a foreign conversation is never counted.
    let conversation = |owner: &str, binding: &str| {
        let at = layer2_core::now_rfc3339();
        crate::store::bindings::documents::conversation_document(
            &layer2_core::sandbox::binding::BindingConversation {
                binding_id: binding.into(),
                profile_transfer: None,
                borrowed: false,
                generation: 1,
                conversation_id: format!("conversation_{binding}"),
                owner: SubjectId::new(owner),
                sandbox_id: layer2_core::SandboxId("sbx_original".into()),
                workspace_id: layer2_core::WorkspaceId::generate(),
                agent_id: layer2_core::AgentId::generate(),
                worktree_id: layer2_core::WorktreeId::generate(),
                state: layer2_core::sandbox::binding::BindingConversationState::Ready,
                created_at: at.clone(),
                updated_at: at,
                revision: 1,
            },
        )
        .unwrap()
    };
    put(
        &db,
        "binding_conversations",
        conversation(OWNER, "bnd_detached"),
    )
    .await;
    put(
        &db,
        "binding_conversations",
        conversation(OTHER, "bnd_foreign"),
    )
    .await;
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).records["binding_conversations"],
        1
    );
    db.collection::<Document>("binding_conversations")
        .delete_one(doc! {"binding_id": "bnd_detached"})
        .await
        .unwrap();
    match verify(checkpoint.clone()).await.unwrap() {
        StepOutcome::Verified {
            residue,
            checkpoint: Some(_),
        } => assert!(residue.is_zero()),
        other => panic!("expected completion evidence once cleared, got {other:?}"),
    }
    assert_eq!(
        db.collection::<Document>("binding_conversations")
            .count_documents(doc! {"binding_id": "bnd_foreign"})
            .await
            .unwrap(),
        1
    );
    // Without a configured Gateway authority nothing proves it empty.
    let unconfigured = executor(&db, Arc::default(), runtime.clone())
        .await
        .with_blobs(Some(objects.clone()));
    assert_eq!(
        residue::run(&unconfigured, &deletion, &owner, &checkpoint)
            .await
            .unwrap_err(),
        unavailable()
    );
    db.drop().await.unwrap();
}
