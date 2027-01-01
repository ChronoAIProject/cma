use crate::store::outbox_debts::DebtOriginExt as _;
use super::*;
use crate::store::account_erasure::{
    catalog_fixture_tests::orphan_debt,
    tests::{count, database, drain, once, put, sandbox, NOW},
};
use crate::store::outbox_debts::CredentialTarget;
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::account_deletion::ErasureInventory;
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
use mongodb::bson::doc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_outbox_erasure_keeps_linked_settlement_in_one_delete() {
    let db = database().await;
    let owner = "acct:transfer";
    let sandbox = "sbx_retired_transfer";
    let keys = DeterministicKeyTree::new(sandbox, "create-fixture", 1);
    let successor = DeterministicKeyTree::new(sandbox, "retire-fixture", 2);
    let kind = CompensationDebtKind::CredentialRevoke;
    let guard = keys.compensation_debt_key(kind);
    let debt = successor.compensation_debt_key(kind);
    let mint = keys.credential_issuance_key();
    let digest = "a".repeat(64);
    let base = |id: &str, operation: &str, fence: i64| {
        doc! {
            "_id": id, "debt_key": id, "kind": kind.as_str(), "status": "settled",
            "sandbox_id": sandbox, "owner_id": owner, "resource_kind": "sandbox",
            "resource_id": sandbox, "op_id": operation, "op_fence": fence,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox)),
            "attempts": 1_i64, "created_at_ms": 0_i64, "next_attempt_at_ms": 0_i64,
        }
    };
    let mut source = base(&guard, "create-fixture", 1);
    source.extend(doc! {
        "payload": {"mint_op_id": mint.as_str()},
        "prepared": {"provider_identity": "fixture-provider", "request_digest": &digest},
        "guard_resolution": {"kind": "transferred_to", "successor_key": &debt,
            "retirement": {"op_id": "retire-fixture", "fence": 2_i64}},
    });
    let mut settled = base(&debt, "retire-fixture", 2);
    let target = CredentialTarget::Mint {
        mint_op_id: mint.to_string(),
        provider_identity: "fixture-provider".into(),
        request_digest: digest,
    };
    settled.extend(doc! {
        "payload": {"targets": [mongodb::bson::serialize_to_bson(&target).unwrap()]},
        "source_guard": &guard,
        "settlement": {"at_ms": 1_i64, "evidence_id": "fixture-revocation"},
    });
    put(&db, OUTBOX_DEBTS, source).await;
    put(&db, OUTBOX_DEBTS, settled).await;
    let erased = drain(&db, owner, &mut Default::default()).await;
    assert_eq!(erased.get(OUTBOX_DEBTS), Some(&2));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_outbox_erasure_preserves_a_parent_with_missing_expected_settlement() {
    use crate::store::outbox_debts::{
        DebtRef, DebtResource, ExpectedDebtGroup, ExpectedDebtGroups, Origin,
        RetirementNoEffectProof,
    };
    use layer2_core::{
        account_deletion::AccountDeletionStore,
        sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        CompensationDebtKind, SandboxId,
    };

    let db = database().await;
    let subject = SubjectId::new("acct:missing-evidence");
    let id = SandboxId("sbx_missing_evidence".into());
    sandbox(&db, subject.as_str(), id.as_str()).await;
    let mut lease = ActiveOpLease::successor(
        None,
        "retire-test".into(),
        MajorOpKind::RetireSandbox,
        "member-test".into(),
        0,
    )
    .unwrap();
    lease.phase = OpExecPhase::Executing;
    let origin = Origin {
        resource: DebtResource::Sandbox(id.clone()),
        sandbox_id: id.clone(),
        owner_id: subject.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        write_fence: lease.op_fence,
    };
    let missing = |kind| ExpectedDebtGroup::Debts {
        debts: vec![DebtRef {
            key: origin.debt_key(kind),
            kind,
            origin_fence: origin.op_fence,
        }],
    };
    let groups = ExpectedDebtGroups {
        credential: missing(CompensationDebtKind::CredentialRevoke),
        channel: missing(CompensationDebtKind::ChannelUnbind),
        home: missing(CompensationDebtKind::HomeStorageRelease),
    };
    let fence = i64::try_from(origin.op_fence).unwrap();
    db.collection::<Document>("sandboxes").update_one(doc! {"_id": id.as_str()}, doc! {"$set": {
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
        "retirement_expected_debt_groups": mongodb::bson::serialize_to_document(&groups).unwrap(),
        "retirement_seal": {"receipt": {"sandbox_id": id.as_str(), "owner": subject.as_str(),
            "op_id": &origin.op_id, "op_fence": fence, "accepted_at_ms": 0_i64}},
        "owner_slot_released": true,
        "owner_slot_release_origin": {"op_id": &origin.op_id, "op_fence": fence},
        "shard_id": i32::from(origin.shard_id()),
    }}).await.unwrap();
    let deletions = MongoAccountDeletionStore::open(&db).await.unwrap();
    deletions
        .request(&subject, "fixture-account-erasure", NOW)
        .await
        .unwrap();
    let parents = db.collection::<Document>("sandboxes");
    let acknowledgement = doc! {"op_id": &origin.op_id, "origin_fence": fence};
    for _ in 0..2 {
        assert_waiting_with_ack(&db, &subject, &id, &acknowledgement).await;
    }

    let kinds = [
        CompensationDebtKind::CredentialRevoke,
        CompensationDebtKind::ChannelUnbind,
        CompensationDebtKind::HomeStorageRelease,
    ];
    let proofs = kinds.map(|kind| RetirementNoEffectProof {
        kind,
        evidence_id: origin
            .key_tree()
            .compensation_effect_key(kind, "no_effect", subject.as_str())
            .to_string(),
        owner_id: subject.clone(),
        sandbox_id: id.clone(),
        op_id: origin.op_id.clone(),
        origin_fence: origin.op_fence,
    });
    let [credential, channel, home] = proofs.each_ref().map(|proof| ExpectedDebtGroup::NoEffect {
        evidence_id: proof.evidence_id.clone(),
    });
    let groups = ExpectedDebtGroups {
        credential,
        channel,
        home,
    };
    parents.update_one(doc! {"_id": id.as_str()}, doc! {"$set": {
        "retirement_expected_debt_groups": mongodb::bson::serialize_to_document(&groups).unwrap(),
        "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&proofs).unwrap(),
    }}).await.unwrap();
    let orphan = orphan_debt(subject.as_str(), "sbx_orphan", "pending");
    put(&db, OUTBOX_DEBTS, orphan.clone()).await;
    parents
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$unset": {
                "quota_release_acknowledgement": "",
            }},
        )
        .await
        .unwrap();
    for _ in 0..2 {
        assert_waiting_with_ack(&db, &subject, &id, &acknowledgement).await;
    }
    let debts = db.collection::<Document>(OUTBOX_DEBTS);
    let orphan_filter = doc! {"_id": &orphan["_id"]};
    assert_eq!(
        debts.find_one(orphan_filter.clone()).await.unwrap(),
        Some(orphan)
    );
    debts.update_one(orphan_filter, doc! {"$set": {
        "status": "settled", "settlement": {"at_ms": 1_i64, "evidence_id": "fixture-unbind"},
    }}).await.unwrap();
    let takeover = lease.take_over("fixture-next-member".into(), 1).unwrap();
    let filter = doc! {"_id": id.as_str()};
    parents
        .update_one(
            filter.clone(),
            doc! {"$set": {
                "op_lease": mongodb::bson::serialize_to_document(&takeover).unwrap(),
            }},
        )
        .await
        .unwrap();
    for (op_id, forged_fence) in [
        (origin.op_id.as_str(), fence + 1),
        ("fixture-predecessor", fence),
    ] {
        parents
            .update_one(
                filter.clone(),
                doc! {"$set": {
                    "owner_slot_release_origin": {"op_id": op_id, "op_fence": forged_fence},
                    "quota_release_acknowledgement": {"op_id": op_id, "origin_fence": forged_fence},
                }},
            )
            .await
            .unwrap();
        assert!(!matches!(
            erase_sandbox_page(&db, filter.clone()).await,
            Ok(1)
        ));
        assert!(parents.find_one(filter.clone()).await.unwrap().is_some());
    }
    parents
        .update_one(
            filter.clone(),
            doc! {"$set": {
                "owner_slot_released": "true",
                "owner_slot_release_origin": {"op_id": &origin.op_id, "op_fence": fence},
                "quota_release_acknowledgement": &acknowledgement,
            }},
        )
        .await
        .unwrap();
    assert!(matches!(
        erase_sandbox_page(&db, filter.clone()).await,
        Err(Error::Blocked(_))
    ));
    parents
        .update_one(filter, doc! {"$set": {"owner_slot_released": true}})
        .await
        .unwrap();
    let counts = drain(&db, subject.as_str(), &mut ErasureInventory::default()).await;
    assert_eq!(counts.get("sandboxes"), Some(&1));
    assert_eq!(counts.get(OUTBOX_DEBTS), Some(&1));
    assert_eq!(count(&db, "account_deletions").await, 1);
    db.drop().await.unwrap();
}

async fn assert_waiting_with_ack(
    db: &Database,
    subject: &SubjectId,
    id: &layer2_core::SandboxId,
    acknowledgement: &Document,
) {
    let batch = once(db, subject, &ErasureInventory::default(), NOW)
        .await
        .unwrap();
    assert!(batch.has_more && batch.waiting && batch.deleted.is_empty());
    let retained = db
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        retained
            .get_document("quota_release_acknowledgement")
            .unwrap(),
        acknowledgement
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_outbox_erasure_blocks_active_and_malformed_late_mint_watch_until_closed() {
    use crate::{
        auth::{keys::KeyIssuer, persistence::SecretValue},
        dependency_test_support::Peer,
        outbox::{
            credential::CredentialSettlement, late_mint_patrol::attempt_watch,
            worker::CredentialEffects,
        },
        sandbox::OwnerTokenSource,
        store::outbox_debts::{OutboxDebtStore, WriteDisposition},
    };
    use axum::http::Method;
    use layer2_core::OutboxStatus;
    use mongodb::Client;
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    struct ToggleGrant(Arc<AtomicBool>);
    #[async_trait::async_trait]
    impl OwnerTokenSource for ToggleGrant {
        async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
            Ok(self
                .0
                .load(Ordering::SeqCst)
                .then(|| SecretValue::new("synthetic-owner-bearer".into())))
        }
    }

    let db = database().await;
    let owner = "acct:late-mint-watch-erasure";
    let subject = SubjectId::new(owner);
    let sandbox_id = "sbx_retired_watch_carrier";
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let keys = DeterministicKeyTree::new(sandbox_id, "create-watch", 1);
    let successor = DeterministicKeyTree::new(sandbox_id, "retire-watch", 2);
    let kind = CompensationDebtKind::CredentialRevoke;
    let guard_key = keys.compensation_debt_key(kind);
    let debt_key = successor.compensation_debt_key(kind);
    let mint = keys.credential_issuance_key();
    let digest = "a".repeat(64);
    let shard = layer2_core::sandbox_shard_id(sandbox_id);

    sandbox(&db, owner, sandbox_id).await;
    let store = OutboxDebtStore::new(&db);
    let now = store.server_time_ms().await.unwrap();
    let base = |id: &str, operation: &str, fence: i64| {
        doc! {
            "_id": id, "debt_key": id, "kind": kind.as_str(), "status": "settled",
            "sandbox_id": sandbox_id, "owner_id": owner, "resource_kind": "sandbox",
            "resource_id": sandbox_id, "op_id": operation, "op_fence": fence,
            "shard_id": i32::from(shard),
            "attempts": 1_i64, "created_at_ms": now - 60_000, "next_attempt_at_ms": now - 60_000,
        }
    };
    let mut source = base(&guard_key, "create-watch", 1);
    source.extend(doc! {
        "payload": {"mint_op_id": mint.as_str()},
        "prepared": {"provider_identity": issuer.provider_identity(), "request_digest": &digest},
        "guard_resolution": {"kind": "transferred_to", "successor_key": &debt_key,
            "retirement": {"op_id": "retire-watch", "fence": 2_i64}},
    });
    let target = CredentialTarget::Mint {
        mint_op_id: mint.to_string(),
        provider_identity: issuer.provider_identity(),
        request_digest: digest.clone(),
    };
    let active_watch = doc! {
        "status": "active",
        "targets": [{
            "mint_op_id": mint.as_str(),
            "provider_identity": issuer.provider_identity(),
            "request_digest": &digest,
            "status": "active",
            "observed_key_ids": [],
            "revoked_key_ids": [],
        }],
        "created_at_ms": now - 5_000,
        "next_patrol_at_ms": now - 100,
        "expires_at_ms": now + 60_000,
        "attempts": 0_i64,
    };
    let mut settled = base(&debt_key, "retire-watch", 2);
    settled.extend(doc! {
        "payload": {"targets": [mongodb::bson::serialize_to_bson(&target).unwrap()]},
        "source_guard": &guard_key,
        "settlement": {"at_ms": now - 5_000, "evidence_id": "fixture-empty-watch"},
        "late_mint_watch": active_watch.clone(),
    });
    put(&db, OUTBOX_DEBTS, source).await;
    put(&db, OUTBOX_DEBTS, settled).await;

    // 1. Patrol encounters a missing grant -> watch stays active with last_error.
    let grant_ok = Arc::new(AtomicBool::new(false));
    let [watch]: [_; 1] = store
        .due_late_mint_watches_in(&[shard], now, 8)
        .await
        .unwrap()
        .try_into()
        .expect("one due active watch");
    let effects_miss = CredentialEffects {
        issuer: issuer.clone(),
        grants: Arc::new(ToggleGrant(grant_ok.clone())),
        exact_keys: None,
        settlement: CredentialSettlement::DirectRevocation,
        reauthorization_recovery: false,
    };
    assert_eq!(
        attempt_watch(
            &store,
            &effects_miss,
            &watch,
            "fixture-member-1",
            &|| true,
            || mongodb::bson::DateTime::now().timestamp_millis(),
            Some(500),
        )
        .await
        .unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Pending))
    );

    // 2. Fresh client attempts account erasure after the grant miss: MUST BLOCK,
    // preserving sandbox, owner records, settled watch carrier, AND linked source_guard.
    let fresh_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let fresh_db = fresh_client.database(db.name());
    let batch = once(&fresh_db, &subject, &ErasureInventory::default(), NOW)
        .await
        .unwrap();
    assert!(batch.has_more && batch.waiting && batch.deleted.is_empty());
    assert_eq!(
        erase_sandbox_page(&fresh_db, doc! {"_id": sandbox_id})
            .await
            .unwrap(),
        0
    );
    assert_eq!(count(&fresh_db, "sandboxes").await, 1);
    assert_eq!(count(&fresh_db, OUTBOX_DEBTS).await, 2);

    // 3. Malformed / unreadable late_mint_watch (and inconsistent target status)
    // MUST also fail closed and block physical erasure on a fresh client!
    let saved_watch = fresh_db
        .collection::<Document>(OUTBOX_DEBTS)
        .find_one(doc! {"_id": &debt_key})
        .await
        .unwrap()
        .unwrap()
        .get_document("late_mint_watch")
        .unwrap()
        .clone();
    for bad_watch in [
        mongodb::bson::Bson::String("corrupt-watch".into()),
        mongodb::bson::Bson::Document(doc! {
            "status": "exhausted",
            "targets": [{
                "mint_op_id": mint.as_str(),
                "provider_identity": issuer.provider_identity(),
                "request_digest": &digest,
                "status": "active",
                "observed_key_ids": [],
                "revoked_key_ids": [],
            }],
        }),
    ] {
        fresh_db
            .collection::<Document>(OUTBOX_DEBTS)
            .update_one(
                doc! {"_id": &debt_key},
                doc! {"$set": {"late_mint_watch": bad_watch}},
            )
            .await
            .unwrap();
        let blocked = once(&fresh_db, &subject, &ErasureInventory::default(), NOW)
            .await
            .unwrap();
        assert!(blocked.has_more && blocked.waiting && blocked.deleted.is_empty());
        assert_eq!(count(&fresh_db, "sandboxes").await, 1);
        assert_eq!(count(&fresh_db, OUTBOX_DEBTS).await, 2);
    }

    // 4. Restore valid watch + owner grant, close watch by revoking late key,
    // and verify account erasure on a fresh client now deletes BOTH linked rows!
    fresh_db
        .collection::<Document>(OUTBOX_DEBTS)
        .update_one(
            doc! {"_id": &debt_key},
            doc! {"$set": {"late_mint_watch": &saved_watch}},
        )
        .await
        .unwrap();
    let fresh_store = OutboxDebtStore::new(&fresh_db);
    let next_due = saved_watch.get_i64("next_patrol_at_ms").unwrap();
    let watch2 = loop {
        let now_srv = fresh_store.server_time_ms().await.unwrap();
        if now_srv >= next_due {
            let due = fresh_store
                .due_late_mint_watches_in(&[shard], now_srv, 8)
                .await
                .unwrap();
            if let [candidate] = due.as_slice() {
                break candidate.clone();
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    };
    grant_ok.store(true, Ordering::SeqCst);
    let effects_ok = CredentialEffects {
        issuer: issuer.clone(),
        grants: Arc::new(ToggleGrant(grant_ok)),
        exact_keys: None,
        settlement: CredentialSettlement::DirectRevocation,
        reauthorization_recovery: false,
    };
    let store_run = fresh_store.clone();
    let late_key_id = "fixture-erasure-late-key";
    let patrol = tokio::spawn(async move {
        attempt_watch(
            &store_run,
            &effects_ok,
            &watch2,
            "fixture-member-2",
            &|| true,
            || mongodb::bson::DateTime::now().timestamp_millis(),
            Some(500),
        )
        .await
    });
    let g1 = peer.next().await;
    assert_eq!(g1.method, Method::GET);
    g1.json(json!({
        "keys": [{ "id": late_key_id, "name": format!("cma:fixture:{}", mint.as_str()), "is_active": true }]
    }));
    let del = peer.next().await;
    assert_eq!(del.method, Method::DELETE);
    assert_eq!(del.uri.path(), format!("/api/v1/api-keys/{late_key_id}"));
    del.respond(204, "");
    for _ in 0..2 {
        let confirm = peer.next().await;
        assert_eq!(confirm.method, Method::GET);
        confirm.json(json!({ "keys": [] }));
    }
    assert_eq!(
        patrol.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Settled))
    );

    let erased = drain(&fresh_db, owner, &mut ErasureInventory::default()).await;
    assert_eq!(erased.get("sandboxes"), Some(&1));
    assert_eq!(erased.get(OUTBOX_DEBTS), Some(&2));
    assert_eq!(count(&fresh_db, OUTBOX_DEBTS).await, 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_outbox_erasure_requires_valid_exhausted_watch_closure_evidence() {
    use crate::store::outbox_debts::OutboxDebtStore;
    use mongodb::Client;

    let db = database().await;
    let owner = "acct:late-mint-exhausted-evidence";
    let subject = SubjectId::new(owner);
    let sandbox_id = "sbx_retired_exhausted_evidence";
    let keys = DeterministicKeyTree::new(sandbox_id, "create-exh", 1);
    let successor = DeterministicKeyTree::new(sandbox_id, "retire-exh", 2);
    let kind = CompensationDebtKind::CredentialRevoke;
    let guard_key = keys.compensation_debt_key(kind);
    let debt_key = successor.compensation_debt_key(kind);
    let mint = keys.credential_issuance_key();
    let provider = "https://issuer.example/v1";
    let digest = "b".repeat(64);
    let shard = layer2_core::sandbox_shard_id(sandbox_id);

    sandbox(&db, owner, sandbox_id).await;
    let store = OutboxDebtStore::new(&db);
    let now = store.server_time_ms().await.unwrap();
    let created_at = now - 60_000;
    let expires_at = now - 10_000;
    let exhausted_target = doc! {
        "mint_op_id": mint.as_str(),
        "provider_identity": provider,
        "request_digest": &digest,
        "status": "exhausted",
        "observed_key_ids": [],
        "revoked_key_ids": [],
    };
    let revoked_target = doc! {
        "mint_op_id": mint.as_str(),
        "provider_identity": provider,
        "request_digest": &digest,
        "status": "revoked",
        "observed_key_ids": [],
        "revoked_key_ids": ["late-closed-1"],
    };
    let base = |id: &str, operation: &str, fence: i64| {
        doc! {
            "_id": id, "debt_key": id, "kind": kind.as_str(), "status": "settled",
            "sandbox_id": sandbox_id, "owner_id": owner, "resource_kind": "sandbox",
            "resource_id": sandbox_id, "op_id": operation, "op_fence": fence,
            "shard_id": i32::from(shard),
            "attempts": 1_i64, "created_at_ms": created_at, "next_attempt_at_ms": created_at,
        }
    };
    let mut source = base(&guard_key, "create-exh", 1);
    source.extend(doc! {
        "payload": {"mint_op_id": mint.as_str()},
        "prepared": {"provider_identity": provider, "request_digest": &digest},
        "guard_resolution": {"kind": "transferred_to", "successor_key": &debt_key,
            "retirement": {"op_id": "retire-exh", "fence": 2_i64}},
    });
    let target = CredentialTarget::Mint {
        mint_op_id: mint.to_string(),
        provider_identity: provider.into(),
        request_digest: digest.clone(),
    };
    let mut carrier = base(&debt_key, "retire-exh", 2);
    carrier.extend(doc! {
        "payload": {"targets": [mongodb::bson::serialize_to_bson(&target).unwrap()]},
        "source_guard": &guard_key,
        "settlement": {"at_ms": created_at, "evidence_id": "fixture-exhausted-evidence"},
    });
    put(&db, OUTBOX_DEBTS, source).await;
    put(&db, OUTBOX_DEBTS, carrier).await;

    let fresh_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let fresh_db = fresh_client.database(db.name());

    // Every malformed or premature terminal watch MUST block physical erasure,
    // retaining BOTH the malformed carrier row AND its linked source_guard row.
    let invalid_watches = [
        // 1. Exhausted watch missing expires_at_ms
        (
            "missing_expires_at_ms",
            doc! {
                "status": "exhausted",
                "targets": [&exhausted_target],
                "created_at_ms": created_at,
                "exhausted_at_ms": now - 1_000,
                "attempts": 2_i64,
            },
        ),
        // 2. Exhausted watch missing exhausted_at_ms
        (
            "missing_exhausted_at_ms",
            doc! {
                "status": "exhausted",
                "targets": [&exhausted_target],
                "created_at_ms": created_at,
                "expires_at_ms": expires_at,
                "attempts": 2_i64,
            },
        ),
        // 3. Premature exhaustion: exhausted_at_ms < expires_at_ms
        (
            "premature_exhausted_before_expiry",
            doc! {
                "status": "exhausted",
                "targets": [&exhausted_target],
                "created_at_ms": created_at,
                "expires_at_ms": expires_at,
                "exhausted_at_ms": expires_at - 1,
                "attempts": 2_i64,
            },
        ),
        // 4. Exhausted watch missing created_at_ms
        (
            "missing_created_at_ms",
            doc! {
                "status": "exhausted",
                "targets": [&exhausted_target],
                "expires_at_ms": expires_at,
                "exhausted_at_ms": expires_at,
                "attempts": 2_i64,
            },
        ),
        // 5. Inverted horizon: expires_at_ms <= created_at_ms
        (
            "inverted_expires_le_created",
            doc! {
                "status": "exhausted",
                "targets": [&exhausted_target],
                "created_at_ms": expires_at,
                "expires_at_ms": expires_at,
                "exhausted_at_ms": expires_at + 100,
                "attempts": 2_i64,
            },
        ),
        // 6. Revoked watch missing revoked_at_ms
        (
            "revoked_missing_revoked_at_ms",
            doc! {
                "status": "revoked",
                "targets": [&revoked_target],
                "created_at_ms": created_at,
                "expires_at_ms": expires_at,
                "revoked_keys": ["late-closed-1"],
                "attempts": 1_i64,
            },
        ),
        // 7. Revoked watch with empty/mismatched revoked_keys
        (
            "revoked_empty_revoked_keys",
            doc! {
                "status": "revoked",
                "targets": [&revoked_target],
                "created_at_ms": created_at,
                "expires_at_ms": expires_at,
                "revoked_at_ms": created_at + 1_000,
                "revoked_keys": [],
                "attempts": 1_i64,
            },
        ),
    ];

    for (label, bad_watch) in invalid_watches {
        fresh_db
            .collection::<Document>(OUTBOX_DEBTS)
            .update_one(
                doc! {"_id": &debt_key},
                doc! {"$set": {"late_mint_watch": bad_watch}},
            )
            .await
            .unwrap();
        let blocked = once(&fresh_db, &subject, &ErasureInventory::default(), NOW)
            .await
            .unwrap();
        assert!(
            blocked.has_more && blocked.waiting && blocked.deleted.is_empty(),
            "case {label} must block account erasure"
        );
        assert_eq!(
            erase_sandbox_page(&fresh_db, doc! {"_id": sandbox_id})
                .await
                .unwrap(),
            0,
            "case {label} must block direct sandbox page erasure"
        );
        assert_eq!(
            count(&fresh_db, "sandboxes").await,
            1,
            "case {label} must retain retired sandbox"
        );
        assert_eq!(
            count(&fresh_db, OUTBOX_DEBTS).await,
            2,
            "case {label} must retain BOTH carrier row and linked source_guard row"
        );
    }

    // Also verify a premature exhausted watch on the linked companion row
    // retains both rows when the successor carrier carries valid closure evidence.
    let valid_exhausted = doc! {
        "status": "exhausted",
        "targets": [&exhausted_target],
        "created_at_ms": created_at,
        "expires_at_ms": expires_at,
        "exhausted_at_ms": expires_at,
        "attempts": 2_i64,
    };
    fresh_db
        .collection::<Document>(OUTBOX_DEBTS)
        .update_one(
            doc! {"_id": &debt_key},
            doc! {"$set": {"late_mint_watch": &valid_exhausted}},
        )
        .await
        .unwrap();
    fresh_db
        .collection::<Document>(OUTBOX_DEBTS)
        .update_one(
            doc! {"_id": &guard_key},
            doc! {"$set": {"late_mint_watch": {
                "status": "exhausted",
                "targets": [&exhausted_target],
                "created_at_ms": created_at,
                "expires_at_ms": expires_at,
                "exhausted_at_ms": expires_at - 10,
                "attempts": 1_i64,
            }}},
        )
        .await
        .unwrap();
    let blocked_companion = once(&fresh_db, &subject, &ErasureInventory::default(), NOW)
        .await
        .unwrap();
    assert!(
        blocked_companion.has_more
            && blocked_companion.waiting
            && blocked_companion.deleted.is_empty()
    );
    assert_eq!(count(&fresh_db, "sandboxes").await, 1);
    assert_eq!(count(&fresh_db, OUTBOX_DEBTS).await, 2);

    // Clear the malformed watch on the companion so only valid exhausted closure
    // evidence remains -> physical erasure atomically deletes sandbox + both rows!
    fresh_db
        .collection::<Document>(OUTBOX_DEBTS)
        .update_one(
            doc! {"_id": &guard_key},
            doc! {"$unset": {"late_mint_watch": ""}},
        )
        .await
        .unwrap();
    let erased = drain(&fresh_db, owner, &mut ErasureInventory::default()).await;
    assert_eq!(erased.get("sandboxes"), Some(&1));
    assert_eq!(erased.get(OUTBOX_DEBTS), Some(&2));
    assert_eq!(count(&fresh_db, "sandboxes").await, 0);
    assert_eq!(count(&fresh_db, OUTBOX_DEBTS).await, 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_outbox_erasure_blocks_abandoned_expired_watch_lease_before_takeover() {
    use crate::{
        auth::{keys::KeyIssuer, persistence::SecretValue},
        dependency_test_support::Peer,
        outbox::{
            credential::CredentialSettlement, late_mint_patrol::attempt_watch,
            worker::CredentialEffects,
        },
        sandbox::OwnerTokenSource,
        store::outbox_debts::{OutboxDebtStore, WriteDisposition},
    };
    use axum::http::Method;
    use layer2_core::OutboxStatus;
    use mongodb::Client;
    use serde_json::json;
    use std::sync::Arc;

    struct FixedGrant;
    #[async_trait::async_trait]
    impl OwnerTokenSource for FixedGrant {
        async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
            Ok(Some(SecretValue::new("synthetic-owner-bearer".into())))
        }
    }

    let db = database().await;
    let owner = "acct:late-mint-abandoned-lease-erasure";
    let subject = SubjectId::new(owner);
    let sandbox_id = "sbx_retired_abandoned_lease";
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let keys = DeterministicKeyTree::new(sandbox_id, "create-abandoned", 1);
    let successor = DeterministicKeyTree::new(sandbox_id, "retire-abandoned", 2);
    let kind = CompensationDebtKind::CredentialRevoke;
    let guard_key = keys.compensation_debt_key(kind);
    let debt_key = successor.compensation_debt_key(kind);
    let mint = keys.credential_issuance_key();
    let digest = "c".repeat(64);
    let shard = layer2_core::sandbox_shard_id(sandbox_id);

    sandbox(&db, owner, sandbox_id).await;
    let store = OutboxDebtStore::new(&db);
    let now = store.server_time_ms().await.unwrap();
    let base = |id: &str, operation: &str, fence: i64| {
        doc! {
            "_id": id, "debt_key": id, "kind": kind.as_str(), "status": "settled",
            "sandbox_id": sandbox_id, "owner_id": owner, "resource_kind": "sandbox",
            "resource_id": sandbox_id, "op_id": operation, "op_fence": fence,
            "shard_id": i32::from(shard),
            "attempts": 1_i64, "created_at_ms": now - 60_000, "next_attempt_at_ms": now - 60_000,
        }
    };
    let mut source = base(&guard_key, "create-abandoned", 1);
    source.extend(doc! {
        "payload": {"mint_op_id": mint.as_str()},
        "prepared": {"provider_identity": issuer.provider_identity(), "request_digest": &digest},
        "guard_resolution": {"kind": "transferred_to", "successor_key": &debt_key,
            "retirement": {"op_id": "retire-abandoned", "fence": 2_i64}},
    });
    let target = CredentialTarget::Mint {
        mint_op_id: mint.to_string(),
        provider_identity: issuer.provider_identity(),
        request_digest: digest.clone(),
    };
    let mut carrier = base(&debt_key, "retire-abandoned", 2);
    carrier.extend(doc! {
        "payload": {"targets": [mongodb::bson::serialize_to_bson(&target).unwrap()]},
        "source_guard": &guard_key,
        "settlement": {"at_ms": now - 5_000, "evidence_id": "fixture-abandoned-watch"},
        "late_mint_watch": {
            "status": "active",
            "targets": [{
                "mint_op_id": mint.as_str(),
                "provider_identity": issuer.provider_identity(),
                "request_digest": &digest,
                "status": "active",
                "observed_key_ids": [],
                "revoked_key_ids": [],
            }],
            "created_at_ms": now - 5_000,
            "next_patrol_at_ms": now - 100,
            "expires_at_ms": now + 60_000,
            "attempts": 0_i64,
        },
    });
    put(&db, OUTBOX_DEBTS, source).await;
    put(&db, OUTBOX_DEBTS, carrier).await;

    // 1. Worker 1 claims the active watch with a short lease, then crashes/restarts
    // without finishing, leaving an active watch whose lease expires un-taken-over.
    let [watch1]: [_; 1] = store
        .due_late_mint_watches_in(&[shard], now, 8)
        .await
        .unwrap()
        .try_into()
        .expect("one due active watch");
    let claim_now = store.server_time_ms().await.unwrap();
    let abandoned_claim = store
        .claim_late_mint_watch(&watch1, "crashed-worker-1", claim_now, claim_now + 600)
        .await
        .unwrap()
        .expect("worker 1 claims watch before crash");
    assert_eq!(abandoned_claim.revision, 1);

    // 2. Wait naturally until the abandoned lease expires BEFORE any takeover.
    let fresh_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let fresh_db = fresh_client.database(db.name());
    let fresh_store = OutboxDebtStore::new(&fresh_db);
    loop {
        if fresh_store.server_time_ms().await.unwrap() >= abandoned_claim.lease_until_ms {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }

    // 3. Account erasure attempt AFTER patrol crash & lease expiry, BEFORE takeover:
    // MUST STILL BLOCK and retain sandbox, carrier row, AND linked source_guard row!
    let blocked = once(&fresh_db, &subject, &ErasureInventory::default(), NOW)
        .await
        .unwrap();
    assert!(blocked.has_more && blocked.waiting && blocked.deleted.is_empty());
    assert_eq!(
        erase_sandbox_page(&fresh_db, doc! {"_id": sandbox_id})
            .await
            .unwrap(),
        0
    );
    assert_eq!(count(&fresh_db, "sandboxes").await, 1);
    assert_eq!(count(&fresh_db, OUTBOX_DEBTS).await, 2);
    let preserved = fresh_db
        .collection::<Document>(OUTBOX_DEBTS)
        .find_one(doc! {"_id": &debt_key})
        .await
        .unwrap()
        .unwrap();
    let preserved_watch = preserved.get_document("late_mint_watch").unwrap();
    assert_eq!(preserved_watch.get_str("status").unwrap(), "active");
    assert_eq!(
        preserved_watch
            .get_document("claim")
            .unwrap()
            .get_str("member")
            .unwrap(),
        "crashed-worker-1"
    );

    // 4. Restarted successor worker takes over the expired lease, revokes the late key,
    // closes the watch, and only then does account erasure delete sandbox + both rows!
    let srv_now = fresh_store.server_time_ms().await.unwrap();
    let [watch2]: [_; 1] = fresh_store
        .due_late_mint_watches_in(&[shard], srv_now, 8)
        .await
        .unwrap()
        .try_into()
        .expect("restarted successor discovers expired-lease watch");
    let effects = CredentialEffects {
        issuer: issuer.clone(),
        grants: Arc::new(FixedGrant),
        exact_keys: None,
        settlement: CredentialSettlement::DirectRevocation,
        reauthorization_recovery: false,
    };
    let store_run = fresh_store.clone();
    let late_key_id = "late-abandoned-1";
    let patrol = tokio::spawn(async move {
        attempt_watch(
            &store_run,
            &effects,
            &watch2,
            "successor-worker-2",
            &|| true,
            || mongodb::bson::DateTime::now().timestamp_millis(),
            Some(500),
        )
        .await
    });
    let g1 = peer.next().await;
    assert_eq!(g1.method, Method::GET);
    g1.json(json!({
        "keys": [{ "id": late_key_id, "name": format!("cma:fixture:{}", mint.as_str()), "is_active": true }]
    }));
    let del = peer.next().await;
    assert_eq!(del.method, Method::DELETE);
    assert_eq!(del.uri.path(), format!("/api/v1/api-keys/{late_key_id}"));
    del.respond(204, "");
    for _ in 0..2 {
        let confirm = peer.next().await;
        assert_eq!(confirm.method, Method::GET);
        confirm.json(json!({ "keys": [] }));
    }
    assert_eq!(
        patrol.await.unwrap().unwrap(),
        Some(WriteDisposition::Applied(OutboxStatus::Settled))
    );

    let erased = drain(&fresh_db, owner, &mut ErasureInventory::default()).await;
    assert_eq!(erased.get("sandboxes"), Some(&1));
    assert_eq!(erased.get(OUTBOX_DEBTS), Some(&2));
    assert_eq!(count(&fresh_db, "sandboxes").await, 0);
    assert_eq!(count(&fresh_db, OUTBOX_DEBTS).await, 0);
    db.drop().await.unwrap();
}
