//! The parent serializes erasure with retention admission and ordinary purge.
use super::{context::Context, guards, ErasureBlock, Error};
use crate::store::{
    account_deletions::MongoAccountDeletionStore, channel_storage_retention,
    durability::majority_collection, ledger_collection_progress, sandboxes::read_sandbox,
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

use std::collections::BTreeMap;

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
                || sandbox.retirement_archive_pending()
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
