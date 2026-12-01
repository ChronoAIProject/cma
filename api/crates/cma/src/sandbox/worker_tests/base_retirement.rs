use super::*;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};

#[derive(Debug, PartialEq)]
pub(super) struct RetirementSnapshot {
    pub parent: Document,
    pub quota: Option<Document>,
    pub debts: Vec<Document>,
    pub hierarchy: BTreeMap<&'static str, Vec<Document>>,
}

pub(super) async fn retirement_snapshot(
    database: &mongodb::Database,
    sandbox: &Sandbox,
) -> RetirementSnapshot {
    let mut session = database.client().start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(mongodb::options::ReadConcern::snapshot())
        .await
        .unwrap();

    let parent = database
        .collection::<Document>("sandboxes")
        .find_one(doc! { "_id": sandbox.id.as_str() })
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    let quota = database
        .collection::<Document>("sandbox_admissions")
        .find_one(doc! { "_id": sandbox.owner.as_str() })
        .session(&mut session)
        .await
        .unwrap();
    let mut hierarchy: BTreeMap<&str, Vec<Document>> = BTreeMap::new();
    for collection in [
        "agents",
        "workspaces",
        "worktrees",
        "agent_commands",
        "outbox_debts",
    ] {
        let filter = if collection == "agent_commands" {
            let agent_ids: Vec<_> = hierarchy["agents"]
                .iter()
                .map(|agent| agent.get_str("_id").unwrap())
                .collect();
            doc! { "agent_id": { "$in": agent_ids } }
        } else {
            doc! { "sandbox_id": sandbox.id.as_str() }
        };
        let mut cursor = database
            .collection::<Document>(collection)
            .find(filter)
            .sort(doc! { "_id": 1 })
            .session(&mut session)
            .await
            .unwrap();
        let rows = cursor.stream(&mut session).try_collect().await.unwrap();
        hierarchy.insert(collection, rows);
    }
    session.abort_transaction().await.unwrap();
    RetirementSnapshot {
        parent,
        quota,
        debts: hierarchy.remove("outbox_debts").unwrap(),
        hierarchy,
    }
}

pub(super) async fn exercise_retirement_mint_reservation() {
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin, PreparedMintIdentity};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::CompensationDebtKind::CredentialRevoke;
    use mongodb::bson::{doc, Document};

    const NOW: i64 = 1_800_000_000_000;
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let database = client.database(&format!(
        "b5_mint_preemption_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let parents = database.collection::<Document>("sandboxes");
    let debts = database.collection::<Document>("outbox_debts");

    for (reserved, skipped) in [(false, 1_u64), (true, 2_u64)] {
        let mut sandbox = harness.create().await;
        sandbox.name = format!("b5-mint-reservation-{skipped}");
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let filter = doc! { "_id": sandbox.id.as_str() };
        let lease = ActiveOpLease::successor(
            None,
            "test-original-provision".into(),
            MajorOpKind::ProvisionSandbox,
            "test-provisioner".into(),
            NOW - 1,
        )
        .unwrap();
        let lease_doc = mongodb::bson::serialize_to_document(&lease).unwrap();
        parents
            .update_one(filter.clone(), doc! { "$set": { "op_lease": &lease_doc } })
            .await
            .unwrap();
        let origin = Origin {
            resource: DebtResource::Sandbox(sandbox.id.clone()),
            sandbox_id: sandbox.id.clone(),
            owner_id: sandbox.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            write_fence: lease.op_fence,
        };
        let writer = store.outbox_debts();
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let guard = writer
            .put_guard(
                &mut session,
                &origin,
                &origin.key_tree().credential_issuance_key(),
                NOW,
            )
            .await
            .unwrap();
        if reserved {
            writer
                .record_mint_dispatch_intent(
                    &mut session,
                    &guard,
                    &PreparedMintIdentity {
                        provider_identity: "a".repeat(64),
                        request_digest: "b".repeat(64),
                    },
                )
                .await
                .unwrap();
        }
        session.commit_transaction().await.unwrap();

        for fence in 2..=1 + skipped {
            let key = cma_service_migrations::lifecycle_v2::debt_key(
                sandbox.id.as_str(),
                CredentialRevoke.as_str(),
                fence,
            );
            debts
                .insert_one(doc! {
                    "_id": &key, "debt_key": &key, "sandbox_id": sandbox.id.as_str(),
                    "owner_id": sandbox.owner.as_str(), "kind": CredentialRevoke.as_str(),
                    "op_fence": i64::try_from(fence).unwrap(), "status": "pending",
                    "payload": { "legacy_provider_key_ids": [format!("migrated-key-{fence}")] },
                    "attempts": 0_i32, "next_attempt_at_ms": NOW, "created_at_ms": NOW,
                    "shard_id": i32::from(origin.shard_id()),
                })
                .await
                .unwrap();
        }
        let request = RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: "test-retirement",
            member: "test-retirer",
            now_ms: NOW,
        };
        let guard_filter = doc! { "_id": &guard.debt_key };
        let before = debts.find_one(guard_filter.clone()).await.unwrap().unwrap();
        parents
            .update_one(
                filter.clone(),
                doc! { "$set": { "credential_issuance_fence": 1_i64 } },
            )
            .await
            .unwrap();
        if !reserved {
            let before_marker = retirement_snapshot(&database, &sandbox).await;
            let events = store.sandbox_events(&sandbox.id, 0, 50).await.unwrap();
            assert!(matches!(
                store
                    .seal_retirement_with_wake(&request, |_, _| panic!("refused seal woke outbox"))
                    .await,
                Err(SandboxStoreError::Corrupt(detail))
                    if detail == "retirement credential issuance fence has no original intent"
            ));
            assert_eq!(
                retirement_snapshot(&database, &sandbox).await,
                before_marker
            );
            assert_eq!(
                store.sandbox_events(&sandbox.id, 0, 50).await.unwrap(),
                events
            );
            parents
                .update_one(
                    filter.clone(),
                    doc! { "$unset": { "credential_issuance_fence": "" } },
                )
                .await
                .unwrap();
        }
        if reserved {
            parents
                .update_one(
                    filter.clone(),
                    doc! { "$set": { "op_lease.op_id": "test-stale-predecessor" } },
                )
                .await
                .unwrap();
            assert!(store.seal_retirement(&request).await.is_err());
            assert_eq!(
                debts.find_one(guard_filter.clone()).await.unwrap(),
                Some(before.clone())
            );
            let rolled_back = parents.find_one(filter.clone()).await.unwrap().unwrap();
            assert_eq!(rolled_back.get_str("status").unwrap(), "provisioning");
            assert!(!rolled_back.contains_key("retirement_preemption"));
            assert!(!rolled_back.contains_key("retirement_seal"));
            parents
                .update_one(filter.clone(), doc! { "$set": { "op_lease": &lease_doc } })
                .await
                .unwrap();
        }
        let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap()
        else {
            panic!("expected retirement to seal with its original mint guard");
        };
        assert_eq!(receipt.op_fence, 2 + skipped);
        let saved = parents.find_one(filter).await.unwrap().unwrap();
        let proof = saved.get_document("retirement_preemption").unwrap();
        assert_eq!(proof.get_str("predecessor_op_id").unwrap(), lease.op_id);
        assert_eq!(proof.get_i64("predecessor_write_fence").unwrap(), 1);
        assert_eq!(proof.get_str("retire_op_id").unwrap(), receipt.op_id);
        assert_eq!(
            proof.get_i64("retire_fence").unwrap(),
            i64::try_from(receipt.op_fence).unwrap()
        );
        assert_eq!(
            proof.get_array("reserved_debts").unwrap().len(),
            skipped as usize
        );
        let settled = debts.find_one(guard_filter).await.unwrap().unwrap();
        assert_eq!(settled.get_str("status").unwrap(), "settled");
        assert_eq!(settled.get("payload"), before.get("payload"));
        let successor = debts.find_one(doc! {
            "sandbox_id": sandbox.id.as_str(), "op_id": request.op_id, "kind": CredentialRevoke.as_str(),
        }).await.unwrap();
        assert_eq!(successor.is_some(), reserved);
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
    }
    database.drop().await.unwrap();
}

pub(super) async fn exercise_retirement_policy(store: crate::store::MongoSandboxStore) {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};

    let store = Arc::new(store);
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap());
    store.create_sandbox(created.clone()).await.unwrap();
    let outcome = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &created.id,
            owner: &created.owner,
            op_id: "retire-policy-fixture",
            member: "live-policy-worker",
            now_ms,
        })
        .await
        .unwrap();
    assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
    let sealed = store.get_sandbox(&created.id).await.unwrap().unwrap();
    assert_eq!(sealed.status, SandboxStatus::Retiring);
    assert!(sealed.purge_after.is_none());

    let source = Arc::new(MutablePolicy(Mutex::new(harness.policy.clone())));
    let worker = harness.worker_with_policy_source(
        "live-policy-worker",
        harness.credentials.clone(),
        Duration::from_secs(60),
        source.clone(),
    );
    worker.install_sealed_retirements(store.clone()).unwrap();
    source
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retention_grace = Duration::from_secs(120);
    assert_eq!(
        worker
            .run_due_in(now, &DispatchRouting::fixture())
            .await
            .unwrap(),
        1
    );
    let retired = store.get_sandbox(&created.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert_eq!(
        retired.purge_after,
        Some(rfc3339_at(now + Duration::from_secs(120)))
    );
}

pub(super) async fn exercise_retirement_revocation_retry(
    error: crate::store::outbox_debts::AttemptError,
) {
    use super::retirement_credentials_tests::CredentialRetirementFixture;
    use crate::sandbox::native_retire::RetirementPublication;
    use crate::store::outbox_debts::{AttemptResult, WriteDisposition};
    use layer2_core::OutboxStatus;

    let fixture = CredentialRetirementFixture::open().await;
    let original = fixture.debt().await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let claim = fixture.claim(now_ms).await;
    let retry_at = now_ms + 1_000;
    let debts = fixture.store.outbox_debts();
    let retry = AttemptResult::Retry {
        next_attempt_at_ms: retry_at,
        error,
    };
    assert_eq!(
        debts.finish_claim(&claim, retry, now_ms).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    let waiting = fixture.debt().await;
    for field in ["_id", "owner_id", "op_fence", "payload"] {
        assert_eq!(waiting.get(field), original.get(field));
    }
    assert_eq!(waiting.get_i64("attempts").unwrap(), 1);
    assert_eq!(waiting.get_i64("next_attempt_at_ms").unwrap(), retry_at);
    assert!(fixture.due(now_ms).await.is_empty());
    fixture.assert_pending().await;

    let remaining = retry_at.saturating_sub(mongodb::bson::DateTime::now().timestamp_millis());
    tokio::time::sleep(Duration::from_millis(
        u64::try_from(remaining.max(0)).unwrap() + 10,
    ))
    .await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let second = fixture.claim(now_ms).await;
    assert_eq!(second.debt_key, claim.debt_key);
    assert!(second.revision > claim.revision);
    let proof = AttemptResult::Settled {
        evidence_id: "fixture-exact-issuer-disposition".into(),
    };
    assert_eq!(
        debts
            .finish_claim(&claim, proof.clone(), now_ms)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    fixture.assert_pending().await;
    assert_eq!(
        debts.finish_claim(&second, proof, now_ms).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let target = fixture.target();
    let publication = fixture
        .store
        .publish_retirement(&target, now_ms, Duration::from_secs(60))
        .await
        .unwrap();
    let RetirementPublication::Retired { purge_after } = publication else {
        panic!("only the matching immutable credential debt may close the parent");
    };
    assert_eq!(fixture.debt().await.get_str("status").unwrap(), "settled");
    assert!(fixture
        .store
        .check_retirement_removal(&target, Some(&purge_after))
        .await
        .unwrap());
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_removal_rechecks_original_retirement_custody() {
    use super::retirement_credentials_tests::CredentialRetirementFixture;
    use crate::sandbox::native_retire::RetirementPublication;
    use crate::store::outbox_debts::{AttemptResult, WriteDisposition};
    use layer2_core::OutboxStatus;

    let fixture = CredentialRetirementFixture::open().await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let claim = fixture.claim(now_ms).await;
    let writer = fixture.store.outbox_debts();
    assert_eq!(
        writer
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-original-grant-finality".into(),
                },
                now_ms
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let target = fixture.target();
    let RetirementPublication::Retired { purge_after } = fixture
        .store
        .publish_retirement(&target, now_ms, Duration::from_secs(60))
        .await
        .unwrap()
    else {
        panic!("original custody must settle before the retention check");
    };
    assert!(fixture
        .store
        .check_retirement_removal(&target, Some(&purge_after))
        .await
        .unwrap());
    let settled = fixture.debt().await;
    let rows = fixture.database.collection::<Document>("outbox_debts");
    let filter = doc! { "_id": &claim.debt_key };
    let change = rows
        .update_one(
            filter.clone(),
            doc! { "$set": { "status": "pending" }, "$unset": { "settlement": "" } },
        )
        .await
        .unwrap();
    assert_eq!(change.modified_count, 1);
    assert!(!fixture
        .store
        .check_retirement_removal(&target, Some(&purge_after))
        .await
        .unwrap());
    assert!(fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .is_some());
    rows.replace_one(filter, settled).await.unwrap();
    assert!(fixture
        .store
        .check_retirement_removal(&target, Some(&purge_after))
        .await
        .unwrap());
    fixture.database.drop().await.unwrap();
}
