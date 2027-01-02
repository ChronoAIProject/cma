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
    SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Database,
};

use std::collections::{BTreeMap, BTreeSet};

mod archive;
#[cfg(test)]
mod archive_tests;
mod authority;
#[cfg(test)]
mod authority_tests;
mod rules;
#[cfg(test)]
mod rules_tests;

pub(in crate::store) const FIELD: &str = "account_erasure_claim_v1";

pub(in crate::store) fn without_claim(mut filter: Document) -> Document {
    filter.insert(FIELD, doc! {"$exists": false});
    filter
}

pub(super) fn exact(claim: &Document) -> Document {
    doc! {"$eq": claim, "$not": {"$type": "array"}}
}

// formal: core — Use the exact claim route and active receipt, check the retained holds before admission, and publish only the confirmed one-row readback. | MongoDB | Reuse the exact retained parent fence for publication and readback. | store::account_erasure::sandbox_claims::authority::claim_write_action
pub(super) async fn confirm_page(
    db: &Database,
    contexts: &mut [Context],
    operations: Option<&BTreeMap<String, AccountDeletionId>>,
) -> Result<bool, Error> {
    let records = MongoAccountDeletionStore::from_database(db);
    let sandboxes = majority_collection::<Document>(db, "sandboxes");
    for context in contexts {
        context.sandbox_claim = None;
        let subject = SubjectId::new(context.subject.clone());
        let operation = operations.map(|operations| {
            operations
                .get(subject.as_str())
                .map(AccountDeletionId::as_str)
        });
        let retained = if operations.is_none() {
            context
                .sandboxes
                .iter()
                .map(|row| row.contains_key(FIELD))
                .collect()
        } else {
            Vec::new()
        };
        let expected = match authority::claim_request(operation, &retained) {
            authority::ClaimRequest::Skip => continue,
            authority::ClaimRequest::Wait => return Ok(false),
            authority::ClaimRequest::Missing => {
                return Err(Error::blocked(
                    subject.as_str(),
                    ErasureBlock::OwnerAuthorityUnavailable,
                ))
            }
            authority::ClaimRequest::Read(expected) => expected,
        };
        let record = records
            .active(&subject)
            .await
            .map_err(|error| Error::Store(error.to_string()))?;
        let receipt = record.as_ref().map(|record| authority::ClaimReceipt {
            deletion: record.id.as_str(),
            subject: record.subject.as_ref().map(SubjectId::as_str),
            running: record.status == AccountDeletionStatus::Running,
            erasing_records: record.step == ErasureStep::EraseRecords,
        });
        if !authority::claim_receipt_matches(expected, subject.as_str(), receipt) {
            return Err(Error::blocked(
                subject.as_str(),
                ErasureBlock::OwnerAuthorityUnavailable,
            ));
        }
        let claim = doc! {"deletion_id": expected};
        for row in &context.sandboxes {
            let sandbox = read_sandbox(row)
                .map_err(|_| Error::InvalidRecord("sandboxes").attribute(subject.as_str()))?;
            let ledger = || {
                ledger_collection_progress::retention_required(row)
                    .map_err(|_| Error::InvalidRecord("sandboxes").attribute(subject.as_str()))
            };
            let row_holds = rules::row_holds(ledger, || archive_holds(row))?;
            let action = match rules::claim_row_action(row_holds, None) {
                rules::ClaimRowAction::ReadAllocations => {
                    let held = channel_storage_retention::required(
                        db,
                        sandbox.id.as_str(),
                        Some(row),
                        None,
                    )
                    .await?;
                    rules::claim_row_action(row_holds, Some(held))
                }
                action => action,
            };
            if !matches!(action, rules::ClaimRowAction::Claim) {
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
            let matched = written.matched_count;
            let action = match authority::claim_write_action(matched, None) {
                authority::ClaimWriteAction::ReadBack => {
                    // A replay can be a Mongo no-op. Confirm the exact claim and parent
                    // snapshot with majority read concern before admitting the page.
                    filter.remove("$or");
                    filter.insert(FIELD, exact(&claim));
                    let present = sandboxes
                        .find_one(filter)
                        .projection(doc! {"_id": 1})
                        .await?
                        .is_some();
                    authority::claim_write_action(matched, Some(present))
                }
                action => action,
            };
            if !matches!(action, authority::ClaimWriteAction::Confirmed) {
                return Ok(false);
            }
        }
        context.sandbox_claim = Some(claim);
    }
    Ok(true)
}

// formal: core — Decode lifecycle presence, then apply the checked archive verdict to the actual library read. | store::account_erasure::sandbox_claims::archive::archive_read_holds
pub(super) fn archive_holds(row: &Document) -> bool {
    use crate::store::retirement_archive::archive_pending;

    let result = match row.get_document("record") {
        Ok(record) if archive::needs_legacy_lifecycle(record.contains_key("lifecycle")) => {
            // Historical aggregates decode this missing field as an empty
            // lifecycle. Preserve the outer archive evidence for validation.
            let mut legacy = row.clone();
            let mut record = record.clone();
            record.insert("lifecycle", Document::new());
            legacy.insert("record", record);
            archive_pending(&legacy)
        }
        _ => archive_pending(row),
    };
    archive::archive_read_holds(result)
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

// formal: core — Follow the retained removal, quota and owner debt checks before qualifying and release the counted page only after a confirmed commit. | MongoDB transaction | Read and update the same fenced page in the caller transaction. | store::account_erasure::sandbox_claims::authority::sandbox_page_end
pub(super) async fn erase_sandbox_page(db: &Database, filter: Document) -> Result<u64, Error> {
    use super::retirement_deferral::{erasure_error, qualify, removal_hold, Removal};

    use authority::{
        sandbox_owner_debt_stage, sandbox_page_end, sandbox_quota_stage, OwnerDebtStage,
        QuotaEvidence, SandboxDeleteStage, SandboxPage, SandboxPageEnd,
    };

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
            // A historical row has no retirement lease, so `qualify` does not look at its remains.
            if removal_hold(&row, &sandbox).is_some() {
                return Ok(SandboxPage::Blocked);
            }
            let owner = &sandbox.owner;
            let lease =
                guards::retirement_lease(&row).map_err(|error| error.attribute(owner.as_str()))?;
            let evidence = QuotaEvidence {
                retirement_lease: lease.is_some(),
                slot_released: released,
                receipt_present: row.contains_key("quota_release_acknowledgement"),
                origin_present: row.contains_key("owner_slot_release_origin"),
            };
            let stage = match sandbox_quota_stage(&evidence, None) {
                SandboxDeleteStage::ReadQuotaReceipt => {
                    let verified = OutboxDebtStore::verify_quota_release_acknowledgement(&row)
                        .map_err(guards::debt_error)?;
                    sandbox_quota_stage(&evidence, Some(verified))
                }
                stage => stage,
            };
            if !matches!(stage, SandboxDeleteStage::CheckOwner) {
                return Ok(SandboxPage::Blocked);
            }

            let first = owners.insert(owner.clone());
            let stage = match sandbox_owner_debt_stage(first, None) {
                OwnerDebtStage::Read => {
                    let closed = debts
                        .erasure_closed_for_owner(&mut session, owner)
                        .await
                        .map_err(guards::debt_error)?
                        .is_closed();
                    sandbox_owner_debt_stage(first, Some(closed))
                }
                stage => stage,
            };
            if !matches!(stage, OwnerDebtStage::Qualify) {
                return Ok(SandboxPage::Blocked);
            }
            match qualify(db, &mut session, &row, &sandbox)
                .await
                .map_err(|error| erasure_error(error).attribute(owner.as_str()))?
            {
                Removal::Ready => {}
                Removal::Deferred => return Ok(SandboxPage::Deferred),
                Removal::Blocked => return Ok(SandboxPage::Blocked),
            }
        }
        let count = sandboxes
            .delete_many(filter)
            .session(&mut session)
            .await?
            .deleted_count;
        Ok(SandboxPage::Removed(count))
    }
    .await;
    match sandbox_page_end(result) {
        SandboxPageEnd::Commit(count) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(count),
            CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error)
            | CommitOutcome::Failed(error) => Err(error.into()),
        },
        SandboxPageEnd::Abort(result) => {
            session.abort_guarded().await?;
            result
        }
    }
}

#[cfg(test)]
#[path = "sandbox_claims_tests.rs"]
mod tests;
