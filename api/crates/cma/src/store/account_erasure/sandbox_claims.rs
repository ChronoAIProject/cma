//! The parent serializes erasure with retention admission and ordinary purge.
use super::{context::Context, guards, ErasureBlock, Error};
use crate::store::{
    account_deletions::MongoAccountDeletionStore,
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
    SubjectId,
};
use mongodb::{
    bson::{doc, Bson, Document},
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

pub(super) async fn erase_sandbox_page(db: &Database, filter: Document) -> Result<u64, Error> {
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    let sandboxes = majority_collection::<Document>(db, "sandboxes");
    let result = async {
        let debts = OutboxDebtStore::new(db);
        let mut owners = BTreeSet::new();
        let mut matched = sandboxes.find(filter.clone()).session(&mut session).await?;
        while let Some(row) = matched.next(&mut session).await.transpose()? {
            let sandbox = read_sandbox(&row).map_err(|_| Error::InvalidRecord("sandboxes"))?;
            if archive_holds(&row) {
                return Ok(None);
            }
            let owner = sandbox.owner;
            if owners.insert(owner.clone())
                && !debts
                    .settled_for_owner(&mut session, &owner)
                    .await
                    .map_err(guards::debt_error)?
                    .is_closed()
            {
                return Ok(None);
            }
            if let Some(lease) = guards::retirement_lease(&row)? {
                if !release_acknowledged(&row)
                    || !guards::settled_retirement(db, &mut session, &owner, &row, &lease).await?
                {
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

fn release_acknowledged(row: &Document) -> bool {
    let Ok(original) = row.get_document("owner_slot_release_origin") else {
        return false;
    };
    let Ok(acknowledgement) = row.get_document("quota_release_acknowledgement") else {
        return false;
    };
    let original_fence = original
        .get_i64("op_fence")
        .or_else(|_| original.get_i32("op_fence").map(i64::from));
    let operation = original.get("op_id");
    let valid_operation = match operation {
        Some(Bson::Null) => true,
        Some(Bson::String(value)) => {
            !value.trim().is_empty() && !value.chars().any(char::is_control)
        }
        _ => false,
    };
    original_fence
        .is_ok_and(|fence| fence > 0 && acknowledgement.get_i64("origin_fence").ok() == Some(fence))
        && valid_operation
        && operation == acknowledgement.get("op_id")
}

#[cfg(test)]
mod tests {
    use crate::store::account_erasure::tests::{database, drain, put};
    use crate::store::outbox_debts::CredentialTarget;
    use cma_service_migrations::lifecycle_v2::OUTBOX_DEBTS;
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
}
