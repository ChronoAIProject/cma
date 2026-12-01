//! The release admission is guarded by the original exclusion and database time.
use super::*;
use crate::retirement_archive::Verification;

impl ArchiveStore {
    /// Retain the exact verification bytes that the custody reader authenticated.
    /// The completion transaction checks this binding again before release.
    pub(crate) async fn retain_verification_evidence(
        &self,
        request: &Request,
        bytes: &[u8],
        verification: &[u8],
    ) -> Result<()> {
        let current = self.inspect(&request.sandbox_id).await?;
        let parent = accepted(&current, request, bytes)?;
        read_verification(&current, request, verification)?;
        let evidence = binary(verification);
        if let Some(stored) = current.get(RESTORE_EVIDENCE) {
            return (stored == &evidence).then_some(()).ok_or(REFUSED);
        }
        let status = parent
            .retirement_archive_pending()
            .then_some("retiring")
            .ok_or(REFUSED)?;
        let changed = self.parents().update_one(
            doc! {
                "_id": &request.sandbox_id, "status": status,
                "op_lease.op_fence": signed(retirement_fence(&current)?, "archive fence").map_err(|_| REFUSED)?,
                "revision": signed(parent.revision, "archive revision").map_err(|_| REFUSED)?,
                RESTORE: current.get(RESTORE).ok_or(REFUSED)?.clone(),
                RESTORE_EVIDENCE: { "$exists": false },
            },
            doc! { "$set": { RESTORE_EVIDENCE: &evidence } },
        ).await;
        if changed.is_ok_and(|result| result.matched_count == 1) {
            return Ok(());
        }
        let observed = self.inspect(&request.sandbox_id).await?;
        accepted(&observed, request, bytes)?;
        (observed.get(RESTORE_EVIDENCE) == Some(&evidence))
            .then_some(())
            .ok_or(REFUSED)
    }

    pub(crate) async fn complete(
        &self,
        request: &Request,
        bytes: &[u8],
        receipt: RetirementArchiveReceipt,
    ) -> Result<()> {
        receipt.validate().map_err(|_| REFUSED)?;
        let mut session = self.client.start_session().await.map_err(|_| REFUSED)?;
        start_transaction(&mut session).await.map_err(|_| REFUSED)?;
        let result = self
            .complete_in(&mut session, request, bytes, &receipt)
            .await
            .and_then(|fresh| {
                // A delayed final write acknowledgement can outlive its proof.
                // Abort before sending commit if admission is no longer current.
                if fresh {
                    crate::retirement_archive::export::exclusion(request)?;
                }
                Ok(())
            });
        if result.is_err() {
            let _ = session.abort_guarded().await;
            return result;
        }
        self.commit_or_reconcile(session, request, bytes, Some(&receipt))
            .await
    }
    async fn complete_in(
        &self,
        session: &mut ClientSession,
        request: &Request,
        bytes: &[u8],
        receipt: &RetirementArchiveReceipt,
    ) -> Result<bool> {
        let current = self
            .parents()
            .find_one(doc! {"_id":&request.sandbox_id})
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?
            .ok_or(REFUSED)?;
        // A sealed parent may advance to Retired and still replay the exact
        // historical receipt. Check its current fence before consulting it.
        if current
            .get("op_lease")
            .is_some_and(|lease| *lease != Bson::Null)
        {
            let fence = retirement_fence(&current)?;
            if check_fence(&self.parents(), session, &request.sandbox_id, fence)
                .await
                .map_err(|_| REFUSED)?
                != FenceCheck::Current
            {
                return Err(REFUSED);
            }
        }
        let mut parent = accepted(&current, request, bytes)?;
        let gate = parent
            .lifecycle
            .retirement_archive
            .as_mut()
            .ok_or(REFUSED)?;
        if let Some(existing) = &gate.verified {
            return if existing == receipt {
                Ok(false)
            } else {
                Err(REFUSED)
            };
        }
        let fence = retirement_fence(&current)?;
        verify_original_seal(&current, request)?;
        verify_receipt(&current, request, receipt)?;
        gate.verified = Some(receipt.clone());
        // Validate the exact original private authority after all census I/O.
        // Committed identical receipts above reconcile without reopening admission.
        let authority = crate::retirement_archive::export::exclusion(request)?;
        let authority: crate::retirement_archive::ExclusionReceipt =
            serde_json::from_slice(&authority).map_err(|_| REFUSED)?;
        self.advance(session, &current, parent, Document::new())
            .await?;
        // Last transactional write: server time, not the CLI clock, admits the
        // release. A delayed command or expired lease aborts the whole transition,
        // including its usage event. No source/custody I/O follows this write.
        require_exclusion_at_release(self, session, request, &authority, fence).await?;
        Ok(true)
    }
}

pub(in crate::store) fn archive_pending(row: &Document) -> Result<bool> {
    let lifecycle = row
        .get_document("record")
        .and_then(|record| record.get_document("lifecycle"))
        .map_err(|_| REFUSED)?;
    let Some(value) = lifecycle
        .get("retirement_archive")
        .filter(|value| **value != Bson::Null)
    else {
        return Ok(false);
    };
    let gate: RetirementArchiveRequirement =
        mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| REFUSED)?;
    gate.validate().map_err(|_| REFUSED)?;
    let Some(receipt) = &gate.verified else {
        return Ok(true);
    };
    let bytes = row
        .get_document(ORIGINAL)
        .and_then(|original| original.get_binary_generic("request"))
        .map_err(|_| REFUSED)?;
    let request: Request = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
    accepted(row, &request, bytes)?;
    verify_original_seal(row, &request)?;
    verify_receipt(row, &request, receipt)?;
    Ok(false)
}

fn verify_receipt(
    row: &Document,
    request: &Request,
    receipt: &RetirementArchiveReceipt,
) -> Result<()> {
    let bytes = row
        .get_binary_generic(RESTORE_EVIDENCE)
        .map_err(|_| REFUSED)?;
    let verification = read_verification(row, request, bytes)?;
    if verification.manifest.sha256 != receipt.manifest_sha256
        || verification.custody_sha256 != receipt.custody_sha256
        || digest(bytes) != receipt.verification_sha256
    {
        return Err(REFUSED);
    }
    Ok(())
}

fn read_verification(row: &Document, request: &Request, bytes: &[u8]) -> Result<Verification> {
    let reference = |field| -> Result<ObjectReceipt> {
        mongodb::bson::deserialize_from_bson(row.get(field).ok_or(REFUSED)?.clone())
            .map_err(|_| REFUSED)
    };
    let manifest = reference(MANIFEST)?;
    let restore = reference(RESTORE)?;
    let verification: Verification = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
    if digest(bytes) != restore.sha256
        || verification.format != 1
        || verification.operation_id != request.operation_id
        || verification.manifest != manifest
        || !crate::retirement_archive::hash(&verification.custody_sha256)
        || !crate::retirement_archive::hash(&verification.restore_sha256)
    {
        return Err(REFUSED);
    }
    Ok(verification)
}

fn verify_original_seal(row: &Document, request: &Request) -> Result<()> {
    let source = row
        .get_document(ORIGINAL)
        .map_err(|_| REFUSED)?
        .get_binary_generic("source")
        .map_err(|_| REFUSED)?;
    if digest(source) != request.source_sha256 {
        return Err(REFUSED);
    }
    let original: Document = mongodb::bson::deserialize_from_slice(source).map_err(|_| REFUSED)?;
    let decode_lease = |document: &Document| {
        mongodb::bson::deserialize_from_bson::<ActiveOpLease>(
            document.get("op_lease").ok_or(REFUSED)?.clone(),
        )
        .map_err(|_| REFUSED)
    };
    let admitted = decode_lease(&original)?;
    let current = decode_lease(row)?;
    let originating_fence = |document: &Document, lease: &ActiveOpLease| {
        crate::store::native_retirement_action::retirement_origin_fence(document, lease)
            .map_err(|_| REFUSED)
    };
    if original.get_str("_id").ok() != Some(request.sandbox_id.as_str())
        || original.get("owner") != row.get("owner")
        || retirement_fence(&original).is_err()
        || admitted.op_id != current.op_id
        || originating_fence(&original, &admitted)? != originating_fence(row, &current)?
    {
        return Err(REFUSED);
    }
    Ok(())
}

async fn require_exclusion_at_release(
    store: &ArchiveStore,
    session: &mut ClientSession,
    request: &Request,
    authority: &crate::retirement_archive::ExclusionReceipt,
    fence: u64,
) -> Result<()> {
    // Re-read immediately before the guard too: the original proof must remain
    // readable and byte-identical even if the usage write took a long time.
    crate::retirement_archive::export::exclusion(request)?;
    let mut filter = release_filter(request, authority)?;
    filter.insert("status", "retiring");
    filter.insert(
        "op_lease.op_fence",
        signed(fence, "archive fence").map_err(|_| REFUSED)?,
    );
    let changed = store
        .parents()
        .update_one(filter, doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}})
        .session(session)
        .await
        .map_err(|_| REFUSED)?;
    if changed.matched_count != 1 {
        return Err(REFUSED);
    }
    Ok(())
}

fn release_filter(
    request: &Request,
    authority: &crate::retirement_archive::ExclusionReceipt,
) -> Result<Document> {
    let timestamp = |value: &str| -> Result<mongodb::bson::DateTime> {
        let seconds = layer2_core::seconds_from_rfc3339(value).ok_or(REFUSED)?;
        let millis = seconds.checked_mul(1000).ok_or(REFUSED)?;
        Ok(mongodb::bson::DateTime::from_millis(
            i64::try_from(millis).map_err(|_| REFUSED)?,
        ))
    };
    Ok(doc! {
        "_id": &request.sandbox_id,
        "record.lifecycle.retirement_archive.operation_id": &request.operation_id,
        "record.lifecycle.retirement_archive.exclusion_sha256": &request.exclusion_sha256,
        "$expr": {"$and": [
            {"$lte": [timestamp(&authority.qualified_at)?, "$$NOW"]},
            {"$lt": ["$$NOW", timestamp(&authority.expires_at)?]}
        ]}
    })
}

#[cfg(test)]
#[path = "completion_guard_tests.rs"]
mod tests;
