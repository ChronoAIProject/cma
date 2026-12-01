use super::settlement::fence;
use super::*;

impl OutboxDebtStore {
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
        let release: OwnerSlotReleaseOrigin = decode(stored)?;
        if release.op_fence == 0 {
            return Err(WriterError::Invalid("slot release fence"));
        }
        if let Some(op_id) = &release.op_id {
            nonempty(op_id)?;
            if let Some(lease) = lease {
                let current_op = string(lease, "op_id")?;
                let current_fence = fence(lease)?;
                let admitted = if lease.contains_key("admitted_fence") {
                    u64::try_from(integer(lease, "admitted_fence")?)
                        .map_err(|_| WriterError::Invalid("admitted release fence"))?
                } else {
                    current_fence
                };
                if (current_op == op_id && admitted != release.op_fence)
                    || (current_op != op_id && release.op_fence >= admitted)
                    || admitted > current_fence
                {
                    return Err(WriterError::Invalid("slot release lineage"));
                }
            }
        } else if release.op_fence != historical_release_fence(row)? {
            return Err(WriterError::Invalid("historical slot release lineage"));
        }
        return Ok(release);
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
