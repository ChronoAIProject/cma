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
