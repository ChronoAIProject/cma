//! Bind owner-slot quota release to the existing MongoDB transaction.

use super::settlement::fence;
use super::*;
use cma_sandbox_ops::outbox_quota_release::{
    acknowledge_quota_release, verify_quota_release, QuotaFence, QuotaReleaseFields,
    QuotaReleaseOrigin, QuotaReleasePort,
};

impl OutboxDebtStore {
    // formal: no decision — Verify the original document with the Sandbox Ops release rules.
    pub(crate) fn verify_quota_release_acknowledgement(
        row: &Document,
    ) -> Result<bool, WriterError> {
        verify_quota_release::<QuotaStore<'_>>(row)
    }

    // formal: no decision — Pass the existing MongoDB transaction and owner to Sandbox Ops.
    pub(super) async fn acknowledge_released_slots(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<u64, WriterError> {
        acknowledge_quota_release(&QuotaStore(self), tx, owner.as_str()).await
    }
}

struct QuotaStore<'a>(&'a OutboxDebtStore);

impl QuotaReleaseFields for QuotaStore<'_> {
    type Error = WriterError;

    // formal: no decision — Retain the original stored-data error.
    fn invalid(reason: &'static str) -> WriterError {
        WriterError::Invalid(reason)
    }

    // formal: no decision — Decode the original accepted BSON integer widths.
    fn integer(row: &Document, field: &str) -> Result<i64, WriterError> {
        integer(row, field)
    }

    // formal: no decision — Read the original stored identity text.
    fn text<'a>(row: &'a Document, field: &str) -> Result<&'a str, WriterError> {
        string(row, field)
    }

    // formal: no decision — Retain the existing stored text validator.
    fn checked_text(value: &str) -> Result<(), WriterError> {
        nonempty(value)
    }

    // formal: no decision — Decode the original optional BSON document.
    fn optional_document<'a>(
        row: &'a Document,
        field: &str,
    ) -> Result<Option<&'a Document>, WriterError> {
        optional_document(row, field)
    }

    // formal: no decision — Read the original stored unsigned fence.
    fn fence(row: &Document) -> Result<u64, WriterError> {
        fence(row)
    }

    // formal: no decision — Preserve the original BSON signed range check.
    fn signed(value: u64) -> Result<i64, WriterError> {
        signed(value)
    }
}

#[async_trait::async_trait]
impl QuotaReleasePort for QuotaStore<'_> {
    type Transaction = ClientSession;
    type Rows = mongodb::SessionCursor<Document>;

    // formal: no decision — Use one identical scalar-only release predicate for scan and CAS.
    fn released_filter(&self, owner: &str) -> Document {
        doc! {
            "owner": owner, "owner_slot_released": true,
            "quota_release_acknowledgement": {"$exists": false},
            // Query equality can also match an array member, so require scalar facts.
            "$expr": {"$and": [
                {"$eq": [{"$type": "$owner"}, "string"]},
                {"$eq": ["$owner", {"$literal": owner}]},
                {"$eq": ["$owner_slot_released", true]},
            ]},
        }
    }

    // formal: no decision — Observe the durable revision of the caller's already serialized owner admission.
    async fn owner_fence(&self, tx: &mut ClientSession, owner: &str) -> Result<i64, WriterError> {
        let owner_ledger = self
            .0
            .owner_admissions
            .find_one(doc! {"_id": owner})
            .session(tx)
            .await?
            .ok_or(WriterError::Superseded)?;
        integer(&owner_ledger, "fence")
    }

    // formal: no decision — Read exactly the original release fields through the same session.
    async fn scan(
        &self,
        tx: &mut ClientSession,
        filter: &Document,
    ) -> Result<Self::Rows, WriterError> {
        Ok(self.0.sandboxes.find(filter.clone())
            .projection(doc! {"_id": 1, "op_lease": 1, "owner_slot_release_origin": 1, "record.work.next_fence": 1, "revision": 1, "status": 1})
            .session(tx)
            .await?)
    }

    // formal: no decision — Read the next cursor result through the same session.
    async fn next(
        &self,
        tx: &mut ClientSession,
        rows: &mut Self::Rows,
    ) -> Result<Option<Document>, WriterError> {
        Ok(rows.next(tx).await.transpose()?)
    }

    // formal: no decision — Project the outcome of the original fenced read.
    async fn check_fence(
        &self,
        tx: &mut ClientSession,
        id: &str,
        fence: u64,
    ) -> Result<QuotaFence, WriterError> {
        Ok(match check_fence(&self.0.sandboxes, tx, id, fence)
            .await
            .map_err(super::writer::guarded_write_error)?
        {
            FenceCheck::Current => QuotaFence::Current,
            FenceCheck::StaleFence => QuotaFence::Stale,
            FenceCheck::Superseded => QuotaFence::Superseded,
        })
    }

    // formal: no decision — Compare and write the original row evidence using the same transaction.
    async fn acknowledge(
        &self,
        tx: &mut ClientSession,
        filter: &Document,
        row: &Document,
        id: &str,
        origin: QuotaReleaseOrigin<'_>,
    ) -> Result<u64, WriterError> {
        let mut filter = filter.clone();
        filter.insert("_id", id);
        filter.insert("revision", integer(row, "revision")?);
        filter.insert(
            "op_lease",
            row.get("op_lease").cloned().unwrap_or(Bson::Null),
        );
        filter.insert(
            "owner_slot_release_origin",
            row.get("owner_slot_release_origin")
                .cloned()
                .unwrap_or(Bson::Null),
        );
        let result = self
            .0
            .sandboxes
            .update_one(
                filter,
                doc! {"$set": {
                    "quota_release_acknowledgement": {
                        "origin_fence": signed(origin.fence)?,
                        "op_id": origin.operation,
                    },
                }},
            )
            .session(tx)
            .await?;
        Ok(result.matched_count)
    }

    // formal: no decision — Return the existing supersession error.
    fn superseded(&self) -> WriterError {
        WriterError::Superseded
    }

    // formal: no decision — Return the existing stale-fence error.
    fn stale_fence(&self) -> WriterError {
        WriterError::StaleFence
    }
}

#[cfg(test)]
fn original_release(
    row: &Document,
    lease: Option<&Document>,
) -> Result<OwnerSlotReleaseOrigin, WriterError> {
    let release = cma_sandbox_ops::outbox_quota_release::original_quota_release::<QuotaStore<'_>>(
        row, lease,
    )?;
    Ok(OwnerSlotReleaseOrigin {
        op_id: release.operation.map(str::to_owned),
        op_fence: release.fence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn released_row(op_id: Option<&str>, fence: i64) -> Document {
        doc! {
            "status": "retired",
            "owner_slot_released": true,
            "owner_slot_release_origin": {"op_id": op_id, "op_fence": fence},
            "quota_release_acknowledgement": {"op_id": op_id, "origin_fence": fence},
            "record": {"work": {"next_fence": 8_i64}},
        }
    }

    #[test]
    fn quota_release_acknowledgement_accepts_historical_and_native_lineage() {
        let verify = OutboxDebtStore::verify_quota_release_acknowledgement;
        let mut historical = released_row(None, 7);
        assert!(verify(&historical).unwrap());
        historical.insert("status", "failed");
        historical.remove("owner_slot_release_origin");
        assert!(verify(&historical).unwrap());

        let winning_lease = doc! {"op_id": "retire", "op_fence": 9_i64, "admitted_fence": 7_i64};
        for (op_id, fence) in [(Some("retire"), 7), (Some("provision"), 6), (None, 7)] {
            let mut row = released_row(op_id, fence);
            row.insert("op_lease", winning_lease.clone());
            assert!(verify(&row).unwrap());
        }
    }

    #[test]
    fn quota_release_acknowledgement_rejects_matching_invalid_lineage() {
        let verify = OutboxDebtStore::verify_quota_release_acknowledgement;
        assert!(verify(&released_row(Some("retire"), 7)).is_err());
        assert!(verify(&released_row(None, 8)).is_err());

        let winning_lease = doc! {"op_id": "retire", "op_fence": 9_i64, "admitted_fence": 7_i64};
        for (op_id, fence) in [(Some("retire"), 9), (Some("provision"), 7), (None, 8)] {
            let mut row = released_row(op_id, fence);
            row.insert("op_lease", winning_lease.clone());
            assert!(verify(&row).is_err());
        }
    }

    #[test]
    fn quota_release_acknowledgement_rejects_malformed_stored_origins() {
        let lease = doc! {"op_id": "retire", "op_fence": 9_i64, "admitted_fence": 7_i64};
        let binary_id = mongodb::bson::Binary {
            subtype: mongodb::bson::spec::BinarySubtype::Generic,
            bytes: b"retire".to_vec(),
        };
        for (stored, op_id) in [
            (doc! {"op_fence": 7_i64}, None),
            (doc! {"op_fence": 7_i64, "unexpected": null}, None),
            (doc! {"op_fence": 7_i64, "op_id": binary_id}, Some("retire")),
            (doc! {"op_fence": 7_i64, "op_id": " "}, None),
            (
                doc! {"op_fence": 7_i64, "op_id": "retire", "unexpected": null},
                Some("retire"),
            ),
            (doc! {"op_fence": 7.0, "op_id": null}, None),
            (doc! {"op_fence": 0, "op_id": null}, None),
        ] {
            let mut row = released_row(op_id, 7);
            if op_id.is_some() {
                row.insert("op_lease", lease.clone());
            }
            row.insert("owner_slot_release_origin", stored);
            assert!(original_release(&row, row.get_document("op_lease").ok()).is_err());
            assert!(OutboxDebtStore::verify_quota_release_acknowledgement(&row).is_err());
        }
    }

    #[test]
    fn quota_release_acknowledgement_requires_an_exact_receipt_and_scalar_release() {
        let verify = OutboxDebtStore::verify_quota_release_acknowledgement;
        let mut row = released_row(None, 7);
        row.remove("quota_release_acknowledgement");
        assert!(!verify(&row).unwrap());

        for acknowledgement in [
            doc! {"origin_fence": 7_i64},
            doc! {"op_id": null, "origin_fence": 8_i64},
            doc! {"op_id": "unrelated", "origin_fence": 7_i64},
        ] {
            row.insert("quota_release_acknowledgement", acknowledgement);
            assert!(!verify(&row).unwrap());
        }
        let mut row = released_row(None, 7);
        row.insert("owner_slot_released", false);
        assert!(!verify(&row).unwrap());
        row.insert("owner_slot_released", vec![true]);
        assert!(verify(&row).is_err());
    }
}
