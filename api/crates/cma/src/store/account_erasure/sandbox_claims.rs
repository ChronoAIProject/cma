//! The parent serializes erasure with retention admission and ordinary purge.
use super::{context::Context, guards, ErasureBlock, Error};
use crate::store::{
    account_deletions::{fence_subject_in_session, MongoAccountDeletionStore},
    channel_storage_retention,
    durability::majority_collection,
    ledger_collection_progress,
    outbox_debts::{DebtWriter, OutboxDebtStore},
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    sandboxes::read_sandbox,
    transaction_terminal::GuardedTerminal as _,
};
use layer2_core::{
    account_deletion::{
        AccountDeletionId, AccountDeletionStatus, AccountDeletionStore, ErasureStep,
    },
    sandbox::SandboxStatus,
    SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Database,
};

use std::collections::{BTreeMap, BTreeSet};

pub(in crate::store) const FIELD: &str = "account_erasure_claim_v1";

pub(in crate::store) fn without_claim(mut filter: Document) -> Document {
    filter.insert(FIELD, doc! {"$exists": false});
    filter
}

pub(super) fn exact(claim: &Document) -> Document {
    doc! {"$eq": claim, "$not": {"$type": "array"}}
}

pub(super) async fn confirm_page(
    db: &Database,
    contexts: &mut [Context],
    operations: Option<&BTreeMap<String, AccountDeletionId>>,
) -> Result<bool, Error> {
    let records = MongoAccountDeletionStore::from_database(db);
    let sandboxes = majority_collection::<Document>(db, "sandboxes");
    for context in contexts {
        context.sandbox_claim = None;
        let Some(operations) = operations else {
            if context.sandboxes.iter().any(|row| row.contains_key(FIELD)) {
                return Ok(false);
            }
            continue;
        };
        let subject = SubjectId::new(context.subject.clone());
        let expected = operations.get(subject.as_str()).ok_or_else(|| {
            Error::blocked(subject.as_str(), ErasureBlock::OwnerAuthorityUnavailable)
        })?;
        records
            .active(&subject)
            .await
            .map_err(|error| Error::Store(error.to_string()))?
            .filter(|record| {
                &record.id == expected
                    && record.subject.as_ref() == Some(&subject)
                    && record.status == AccountDeletionStatus::Running
                    && record.step == ErasureStep::EraseRecords
            })
            .ok_or_else(|| {
                Error::blocked(subject.as_str(), ErasureBlock::OwnerAuthorityUnavailable)
            })?;
        let claim = doc! {"deletion_id": expected.as_str()};
        for row in &context.sandboxes {
            let sandbox = read_sandbox(row)
                .map_err(|_| Error::InvalidRecord("sandboxes").attribute(subject.as_str()))?;
            if ledger_collection_progress::retention_required(row)
                .map_err(|_| Error::InvalidRecord("sandboxes").attribute(subject.as_str()))?
                || archive_holds(row)
                || channel_storage_retention::required(db, sandbox.id.as_str(), Some(row), None)
                    .await?
            {
                return Err(Error::blocked(
                    subject.as_str(),
                    ErasureBlock::RetirementArchiveHold {
                        sandbox_id: sandbox.id.as_str().into(),
                    },
                ));
            }
            let mut filter = guards::retired_sandbox_fence(row, &sandbox)?;
            filter.insert(ledger_collection_progress::MARKER, doc! {"$exists": false});
            channel_storage_retention::exclude_markers(&mut filter);
            filter.insert(
                "$or",
                vec![without_claim(doc! {}), doc! {FIELD: exact(&claim)}],
            );
            let written = sandboxes
                .update_one(filter.clone(), doc! {"$set": {FIELD: &claim}})
                .await?;
            if written.matched_count != 1 {
                return Ok(false);
            }
            // A replay can be a Mongo no-op. Confirm the exact claim and parent
            // snapshot with majority read concern before admitting the page.
            filter.remove("$or");
            filter.insert(FIELD, exact(&claim));
            if sandboxes
                .find_one(filter)
                .projection(doc! {"_id": 1})
                .await?
                .is_none()
            {
                return Ok(false);
            }
        }
        context.sandbox_claim = Some(claim);
    }
    Ok(true)
}

pub(super) fn archive_holds(row: &Document) -> bool {
    use crate::store::retirement_archive::archive_pending;

    if let Ok(record) = row.get_document("record") {
        if !record.contains_key("lifecycle") {
            // Historical aggregates decode this missing field as an empty
            // lifecycle. Preserve the outer archive evidence for validation.
            let mut legacy = row.clone();
            let mut record = record.clone();
            record.insert("lifecycle", Document::new());
            legacy.insert("record", record);
            return archive_pending(&legacy).unwrap_or(true);
        }
    }
    archive_pending(row).unwrap_or(true)
}

pub(super) async fn acknowledge_owner_release(
    db: &Database,
    owner: &SubjectId,
) -> Result<(), Error> {
    if majority_collection::<Document>(db, "sandboxes")
        .find_one(doc! {
            "owner": owner.as_str(), "owner_slot_released": true,
            "quota_release_acknowledgement": {"$exists": false},
            "$expr": {"$eq": ["$owner_slot_released", true]},
        })
        .projection(doc! {"_id": 1})
        .await?
        .is_none()
    {
        return Ok(());
    }
    // The local offset must survive an unrelated external settlement failure.
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    let result = async {
        if !fence_subject_in_session(db, owner, &mut session).await? {
            return Err(Error::blocked(
                owner.as_str(),
                ErasureBlock::OwnerAuthorityUnavailable,
            ));
        }
        OutboxDebtStore::new(db)
            .offset_quota_release(&mut session, owner)
            .await
            .map_err(guards::debt_error)?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        session.abort_guarded().await?;
        return Err(error);
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Retry(error)
        | CommitOutcome::Unknown(error)
        | CommitOutcome::Failed(error) => Err(error.into()),
    }
}

pub(super) async fn erase_sandbox_page(db: &Database, filter: Document) -> Result<u64, Error> {
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    let sandboxes = majority_collection::<Document>(db, "sandboxes");
    let result = async {
        let debts = OutboxDebtStore::new(db);
        let mut owners = BTreeSet::new();
        let mut matched = sandboxes.find(filter.clone()).session(&mut session).await?;
        while let Some(row) = matched.next(&mut session).await.transpose()? {
            let released =
                guards::released_owner_slot(&row).map_err(|error| match row.get_str("owner") {
                    Ok(owner)
                        if row
                            .get_document("record")
                            .and_then(|record| record.get_str("owner"))
                            .ok()
                            == Some(owner) =>
                    {
                        error.attribute(owner)
                    }
                    _ => error,
                })?;
            let sandbox = read_sandbox(&row).map_err(|_| Error::InvalidRecord("sandboxes"))?;
            if sandbox.status != SandboxStatus::Retired || archive_holds(&row) {
                return Ok(None);
            }
            let owner = sandbox.owner;
            let lease =
                guards::retirement_lease(&row).map_err(|error| error.attribute(owner.as_str()))?;
            let quota_required = lease.is_some()
                || released
                || row.contains_key("quota_release_acknowledgement")
                || row.contains_key("owner_slot_release_origin");
            if quota_required
                && !OutboxDebtStore::verify_quota_release_acknowledgement(&row)
                    .map_err(guards::debt_error)?
            {
                return Ok(None);
            }
            if owners.insert(owner.clone())
                && !debts
                    .settled_for_owner(&mut session, &owner)
                    .await
                    .map_err(guards::debt_error)?
                    .is_closed()
            {
                return Ok(None);
            }
            if let Some(lease) = lease {
                if !guards::settled_retirement(db, &mut session, &owner, &row, &lease).await? {
                    return Ok(None);
                }
            }
        }
        let count = sandboxes
            .delete_many(filter)
            .session(&mut session)
            .await?
            .deleted_count;
        Ok(Some(count))
    }
    .await;
    match result {
        Ok(Some(count)) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(count),
            CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error)
            | CommitOutcome::Failed(error) => Err(error.into()),
        },
        refused => {
            session.abort_guarded().await?;
            refused.map(|count| count.unwrap_or_default())
        }
    }
}

#[cfg(test)]
mod tests {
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
        let [credential, channel, home] =
            proofs.each_ref().map(|proof| ExpectedDebtGroup::NoEffect {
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
            parents.update_one(filter.clone(), doc! {"$set": {
                "owner_slot_release_origin": {"op_id": op_id, "op_fence": forged_fence},
                "quota_release_acknowledgement": {"op_id": op_id, "origin_fence": forged_fence},
            }}).await.unwrap();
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
}
