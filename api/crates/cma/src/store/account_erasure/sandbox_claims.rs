//! The parent serializes erasure with retention admission and ordinary purge.
use super::{context::Context, guards, ErasureBlock, Error};
use crate::store::{
    account_deletions::{fence_subject_in_session, MongoAccountDeletionStore},
    channel_storage_retention,
    durability::majority_collection,
    ledger_collection_progress,
    outbox_debts::{DebtWriter, OutboxDebtStore, SettlementGateExt as _},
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
    use super::retirement_deferral::{erasure_error, qualify, Removal};

    enum Page {
        Removed(u64),
        Deferred,
        Blocked,
    }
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
                return Ok(Page::Blocked);
            }
            let owner = &sandbox.owner;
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
                return Ok(Page::Blocked);
            }
            if owners.insert(owner.clone())
                && !debts
                    .erasure_closed_for_owner(&mut session, owner)
                    .await
                    .map_err(guards::debt_error)?
                    .is_closed()
            {
                return Ok(Page::Blocked);
            }
            match qualify(db, &mut session, &row, &sandbox)
                .await
                .map_err(|error| erasure_error(error).attribute(owner.as_str()))?
            {
                Removal::Ready => {}
                Removal::Deferred => return Ok(Page::Deferred),
                Removal::Blocked => return Ok(Page::Blocked),
            }
        }
        let count = sandboxes
            .delete_many(filter)
            .session(&mut session)
            .await?
            .deleted_count;
        Ok(Page::Removed(count))
    }
    .await;
    match result {
        Ok(page @ (Page::Removed(_) | Page::Deferred)) => {
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(match page {
                    Page::Removed(count) => count,
                    Page::Deferred | Page::Blocked => 0,
                }),
                CommitOutcome::Retry(error)
                | CommitOutcome::Unknown(error)
                | CommitOutcome::Failed(error) => Err(error.into()),
            }
        }
        refused => {
            session.abort_guarded().await?;
            refused.map(|_| 0)
        }
    }
}

#[cfg(test)]
#[path = "sandbox_claims_tests.rs"]
mod tests;
