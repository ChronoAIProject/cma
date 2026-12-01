use super::settlement::fence;
use super::*;

impl OutboxDebtStore {
    /// Verify the local release on the full parent read in the caller's deletion transaction.
    pub(crate) fn verify_quota_release_acknowledgement(
        row: &Document,
    ) -> Result<bool, WriterError> {
        match row.get("owner_slot_released") {
            Some(Bson::Boolean(true)) => {}
            Some(Bson::Boolean(false)) | None => return Ok(false),
            _ => return Err(WriterError::Invalid("owner slot release flag")),
        }
        let Some(acknowledgement) = optional_document(row, "quota_release_acknowledgement")? else {
            return Ok(false);
        };
        let release = original_release(row, optional_document(row, "op_lease")?)?;
        let op_id = release.op_id.map_or(Bson::Null, Bson::String);
        Ok(acknowledgement.len() == 2
            && integer(acknowledgement, "origin_fence")? == signed(release.op_fence)?
            && acknowledgement.get("op_id") == Some(&op_id))
    }

    pub(super) async fn acknowledge_released_slots(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<u64, WriterError> {
        nonempty(owner.as_str())?;
        // The caller has already acquired the owner admission fence in this
        // transaction. Reading its durable revision here binds the offset to
        // that same owner serialization and refuses an ownerless shortcut.
        let owner_ledger = self
            .owner_admissions
            .find_one(doc! {"_id": owner.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(WriterError::Superseded)?;
        if integer(&owner_ledger, "fence")? < 0 {
            return Err(WriterError::Invalid("owner admission fence"));
        }
        let released = doc! {
            "owner": owner.as_str(), "owner_slot_released": true,
            "quota_release_acknowledgement": {"$exists": false},
            // Query equality also matches an element of an array. The
            // expression requires the exact scalar facts in both reads and CAS.
            "$expr": {"$and": [
                {"$eq": [{"$type": "$owner"}, "string"]},
                {"$eq": ["$owner", {"$literal": owner.as_str()}]},
                {"$eq": ["$owner_slot_released", true]},
            ]},
        };
        let mut rows = self.sandboxes.find(released.clone())
            .projection(doc! {"_id": 1, "op_lease": 1, "owner_slot_release_origin": 1, "record.work.next_fence": 1, "revision": 1, "status": 1})
            .session(&mut *tx).await?;
        let mut acknowledged = 0;
        while let Some(row) = rows.next(tx).await.transpose()? {
            let id = string(&row, "_id")?;
            let lease = optional_document(&row, "op_lease")?;
            let release = original_release(&row, lease)?;
            if let Some(lease) = lease {
                match check_fence(&self.sandboxes, tx, id, fence(lease)?).await? {
                    FenceCheck::Current => {}
                    FenceCheck::StaleFence => return Err(WriterError::StaleFence),
                    FenceCheck::Superseded => return Err(WriterError::Superseded),
                }
            }
            let mut filter = released.clone();
            filter.insert("_id", id);
            filter.insert("revision", integer(&row, "revision")?);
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
                .sandboxes
                .update_one(
                    filter,
                    doc! {"$set": {
                        "quota_release_acknowledgement": {"origin_fence": signed(release.op_fence)?, "op_id": release.op_id},
                    }},
                )
                .session(&mut *tx)
                .await?;
            if result.matched_count != 1 {
                return Err(WriterError::Superseded);
            }
            acknowledged += 1;
        }
        Ok(acknowledged)
    }
}

fn original_release(
    row: &Document,
    lease: Option<&Document>,
) -> Result<OwnerSlotReleaseOrigin, WriterError> {
    if let Some(stored) = optional_document(row, "owner_slot_release_origin")? {
        if stored.len() != 2 {
            return Err(WriterError::Invalid("slot release origin fields"));
        }
        // The historical marker is an explicit BSON null. Serde's Option
        // decoding also permits a missing marker and can coerce binary IDs.
        let op_id = match stored.get("op_id") {
            Some(Bson::Null) => None,
            Some(Bson::String(op_id)) => {
                nonempty(op_id)?;
                Some(op_id.clone())
            }
            _ => return Err(WriterError::Invalid("slot release operation")),
        };
        let op_fence = fence(stored)?;
        if op_fence == 0 {
            return Err(WriterError::Invalid("slot release fence"));
        }
        if let Some(op_id) = &op_id {
            let lease = lease.ok_or(WriterError::Invalid("native slot release without lease"))?;
            let current_op = string(lease, "op_id")?;
            let current_fence = fence(lease)?;
            let admitted = if lease.contains_key("admitted_fence") {
                u64::try_from(integer(lease, "admitted_fence")?)
                    .map_err(|_| WriterError::Invalid("admitted release fence"))?
            } else {
                current_fence
            };
            if (current_op == op_id && admitted != op_fence)
                || (current_op != op_id && op_fence >= admitted)
                || admitted > current_fence
            {
                return Err(WriterError::Invalid("slot release lineage"));
            }
        } else if op_fence != historical_release_fence(row)? {
            return Err(WriterError::Invalid("historical slot release lineage"));
        }
        return Ok(OwnerSlotReleaseOrigin { op_id, op_fence });
    }
    // U4 advances a separate work fence on a lease-less historical Failed row.
    if lease.is_some() || string(row, "status")? != "failed" {
        return Err(WriterError::Invalid("missing original slot release"));
    }
    Ok(OwnerSlotReleaseOrigin {
        op_id: None,
        op_fence: historical_release_fence(row)?,
    })
}

fn historical_release_fence(row: &Document) -> Result<u64, WriterError> {
    let work = row
        .get_document("record")
        .ok()
        .and_then(|record| record.get_document("work").ok())
        .ok_or(WriterError::Invalid("historical release fence"))?;
    let next = integer(work, "next_fence")?;
    if next <= 1 {
        return Err(WriterError::Invalid("historical release fence"));
    }
    Ok((next - 1) as u64)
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
