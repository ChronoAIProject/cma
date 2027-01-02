//! The release admission is guarded by the original exclusion and database time.
use super::*;
use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::sandbox_transactions::atomic_retire::{publish_in_transaction, Seal};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::MongoSandboxStore;
use cma_core_store::retirement_archive::evidence::{
    check_receipt, pending, read_verification, verify_receipt,
};
use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
    retirement_readback_matches, retirement_terminal_action, RetirementIdentity,
    RetirementTerminalAction, RetirementTerminalStage,
};
use layer2_core::sandbox::{store::SandboxStoreError, SandboxHome};

impl MongoSandboxStore {
    // formal: blocked — Run publication and read the exact committed parent after an unknown reply. | MongoDB transaction and majority read | retirement_terminal_action selects the readback; retirement_readback_matches checks its decoded postimage. | sandbox::worker_tests::native_suspension_tests::retirement_tests::b5_mongo_contracts::retirement_wake_requires_an_exact_seal_after_an_unknown_commit
    pub(crate) async fn publish_retirement(
        &self,
        target: &RetireTarget<'_>,
        now_ms: i64,
        retention: std::time::Duration,
    ) -> std::result::Result<RetirementPublication, SandboxStoreError> {
        let write_store = self.clone();
        let verify_store = self.clone();
        let sandbox_id = target.sandbox_id.clone();
        let owner = target.owner.clone();
        let op_id = target.op_id.to_owned();
        let fence = target.write_fence;
        let (verify_id, verify_owner, verify_op_id) =
            (sandbox_id.clone(), owner.clone(), op_id.clone());
        // The retry and commit reconciliation futures each retain the original
        // identity without borrowing the caller's target.
        self.retirement_transaction(
            async move |tx| {
                let target = RetireTarget {
                    sandbox_id: &sandbox_id,
                    owner: &owner,
                    op_id: &op_id,
                    write_fence: fence,
                };
                publish_in_transaction(&write_store, tx, &target, now_ms, retention).await
            },
            async move |result| {
                let RetirementTerminalAction::ReadEnd(purge_after) =
                    retirement_terminal_action::<()>(RetirementTerminalStage::Uncertain(&result))
                else {
                    return Ok(None);
                };
                let row = verify_store
                    .read_retirement_receipt(
                        "terminal retirement commit",
                        doc! {
                            "_id": verify_id.as_str(),
                            "owner": verify_owner.as_str(),
                            "status": "retired",
                            "op_lease.op_id": verify_op_id.as_str(),
                            "op_lease.op_fence": signed(fence, "retirement publication fence")
                                .map_err(SandboxStoreError::Corrupt)?,
                            "purge_after": purge_after,
                        },
                    )
                    .await?;
                let RetirementTerminalAction::CheckReadback(row) =
                    retirement_terminal_action(RetirementTerminalStage::Readback(row))
                else {
                    return Ok(None);
                };
                let (sandbox, lease, _) = Seal::read_snapshot(&row)?;
                if !retirement_readback_matches(
                    RetirementIdentity {
                        sandbox: verify_id.as_str(),
                        owner: verify_owner.as_str(),
                        operation: &verify_op_id,
                        write_fence: fence,
                    },
                    purge_after,
                    RetirementIdentity {
                        sandbox: sandbox.id.as_str(),
                        owner: sandbox.owner.as_str(),
                        operation: &lease.op_id,
                        write_fence: lease.op_fence,
                    },
                    sandbox.status,
                    sandbox.purge_after.as_deref(),
                ) {
                    return Err(SandboxStoreError::Corrupt(
                        "retirement publication disagrees with the committed parent".into(),
                    ));
                }
                Ok(Some(result))
            },
        )
        .await
    }
}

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
        verify_original_seal(&current, request)?;
        let checked = read_verification(&current, request, verification)?;
        let gate = parent
            .lifecycle
            .retirement_archive
            .as_ref()
            .ok_or(REFUSED)?;
        if let Some(receipt) = &gate.verified {
            check_receipt(&checked, verification, receipt)?;
        }
        let evidence = binary(verification);
        if let Some(stored) = current.get(RESTORE_EVIDENCE) {
            return (stored == &evidence).then_some(()).ok_or(REFUSED);
        }
        let stored_gate = current
            .get_document("record")
            .and_then(|record| record.get_document("lifecycle"))
            .and_then(|lifecycle| lifecycle.get_document("retirement_archive"))
            .map_err(|_| REFUSED)?;
        let status = current.get_str("status").map_err(|_| REFUSED)?;
        let lease = current.get("op_lease").cloned().unwrap_or(Bson::Null);
        if lease != Bson::Null {
            retirement_fence(&current)?;
        }
        let changed = self
            .parents()
            .update_one(
                doc! {
                    "_id": &request.sandbox_id, "status": status,
                "owner": parent.owner.as_str(),
                    "op_lease": lease,
                    "revision": signed(parent.revision, "archive revision").map_err(|_| REFUSED)?,
                    "record.lifecycle.retirement_archive": stored_gate,
                    ORIGINAL: current.get(ORIGINAL).ok_or(REFUSED)?.clone(),
                    MANIFEST: current.get(MANIFEST).ok_or(REFUSED)?.clone(),
                    RESTORE: current.get(RESTORE).ok_or(REFUSED)?.clone(),
                    RESTORE_EVIDENCE: { "$exists": false },
                },
                doc! { "$set": { RESTORE_EVIDENCE: &evidence } },
            )
            .await;
        if changed.is_ok_and(|result| result.matched_count == 1) {
            return Ok(());
        }
        let observed = self.inspect(&request.sandbox_id).await?;
        let parent = accepted(&observed, request, bytes)?;
        verify_original_seal(&observed, request)?;
        let checked = read_verification(&observed, request, verification)?;
        if let Some(receipt) = parent
            .lifecycle
            .retirement_archive
            .and_then(|gate| gate.verified)
        {
            check_receipt(&checked, verification, &receipt)?;
        }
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
                if current.contains_key(RESTORE_EVIDENCE) {
                    verify_original_seal(&current, request)?;
                    verify_receipt(&current, request, receipt)?;
                }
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

/// Purge and verified account erasure call this inside their deletion session.
/// Only authorized account erasure omits the normal retention deadline.
pub(in crate::store) async fn retirement_allows_removal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    retention_now: Option<&str>,
) -> std::result::Result<bool, ApplyError> {
    use crate::store::sandbox_transactions::atomic_retire::{corrupt, guard_error, Parent, Seal};
    use layer2_core::sandbox::lifecycle::SandboxStatus;
    use mongodb::bson::DateTime;

    let current = check_fence(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
    )
    .await
    .map_err(guard_error)?;
    if current != FenceCheck::Current {
        return Ok(false);
    }
    let Some(parent) = Parent::load(store, tx, target.sandbox_id, target.owner).await? else {
        return Ok(false);
    };
    let Some(lease) = parent
        .lease
        .as_ref()
        .filter(|lease| lease.op_kind == MajorOpKind::RetireSandbox && lease.op_id == target.op_id)
    else {
        return Ok(false);
    };
    if parent.status != SandboxStatus::Retired || parent.archive_pending()? {
        return Ok(false);
    }
    let deadline = parent
        .aggregate
        .purge_after
        .as_deref()
        .ok_or_else(|| corrupt("retirement deadline is missing"))?;
    let deadline = DateTime::parse_rfc3339_str(deadline).map_err(corrupt)?;
    if let Some(now) = retention_now {
        let now = DateTime::parse_rfc3339_str(now).map_err(corrupt)?;
        if now < deadline {
            return Ok(false);
        }
    }
    let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
    seal.is_settled(store, tx, target.write_fence).await
}

// formal: open — Pass the original row to the archive gate with the ordered accepted-source and original-seal validators. | cma_core_store::retirement_archive::evidence::pending
pub(in crate::store) fn archive_pending(row: &Document) -> Result<bool> {
    pending(row, |row, request, bytes| {
        accepted(row, request, bytes)?;
        verify_original_seal(row, request)
    })
}

// formal: open — Retain the original BSON, Sandbox, event and Home decoders before qualifying either seal form. | cma_core_store::retirement_archive::seal_rules::archive_original_route
fn verify_original_seal(row: &Document, request: &Request) -> Result<()> {
    use cma_core_store::retirement_archive::seal_rules::{
        archive_evidence_text_matches, archive_numbered_seal, archive_original_route,
        historical_archive_seal, ArchiveLeaseField, HistoricalArchiveSeal, NumberedArchiveSeal,
        OriginalArchiveLease,
    };

    let evidence = row.get_document(ORIGINAL).map_err(|_| REFUSED)?;
    let source = evidence.get_binary_generic("source").map_err(|_| REFUSED)?;
    if !archive_evidence_text_matches(Ok::<_, ()>(&digest(source)), &request.source_sha256) {
        return Err(REFUSED);
    }
    let original: Document = mongodb::bson::deserialize_from_slice(source).map_err(|_| REFUSED)?;
    let stored_lease = match original.get("op_lease") {
        None => ArchiveLeaseField::Missing,
        Some(Bson::Null) => ArchiveLeaseField::Null,
        Some(value) => ArchiveLeaseField::Stored(value),
    };
    match archive_original_route(
        original.get_str("_id"),
        &request.sandbox_id,
        (original.get("owner"), row.get("owner")),
        stored_lease,
        |original, retained| original == retained,
    ) {
        OriginalArchiveLease::Refused => Err(REFUSED),
        OriginalArchiveLease::Historical => {
            let intent = evidence.get_binary_generic("intent").map_err(|_| REFUSED)?;
            let source_parent = read_sandbox(&original).map_err(|_| REFUSED)?;
            let intent_row: Document =
                mongodb::bson::deserialize_from_slice(intent).map_err(|_| REFUSED)?;
            let event =
                crate::store::sandbox_events::read_event(&intent_row).map_err(|_| REFUSED)?;
            let home = source_parent
                .lifecycle
                .home
                .as_deref()
                .and_then(SandboxHome::attachment)
                .ok_or(REFUSED)?;
            if !historical_archive_seal(HistoricalArchiveSeal::Parent {
                status: source_parent.status,
                revision: source_parent.revision,
                expected: request.expected_revision,
            }) {
                return Err(REFUSED);
            }
            let identity = home.identity();
            if !archive_evidence_text_matches(identity.as_deref(), &request.home_identity) {
                return Err(REFUSED);
            }
            let transition = match event.kind {
                layer2_core::sandbox::SandboxEventKind::StatusChanged { to, .. } => Some(to),
                _ => None,
            };
            if !historical_archive_seal(HistoricalArchiveSeal::Intent {
                digest: &digest(intent),
                expected_digest: &request.retirement_intent_sha256,
                sandbox: event.sandbox_id.as_str(),
                expected_sandbox: source_parent.id.as_str(),
                transition,
            }) {
                return Err(REFUSED);
            }
            Ok(())
        }
        OriginalArchiveLease::Numbered(admitted) => {
            let decode_lease = |value: &Bson| {
                mongodb::bson::deserialize_from_bson::<ActiveOpLease>(value.clone())
                    .map_err(|_| REFUSED)
            };
            let admitted = decode_lease(admitted)?;
            let current = decode_lease(row.get("op_lease").ok_or(REFUSED)?)?;
            if !archive_numbered_seal(NumberedArchiveSeal::Lease {
                original: retirement_fence(&original),
                admitted_id: &admitted.op_id,
                current_id: &current.op_id,
            }) {
                return Err(REFUSED);
            }
            let originating_fence = |document: &Document, lease: &ActiveOpLease| {
                crate::store::native_retirement_action::retirement_origin_fence(document, lease)
                    .map_err(|_| REFUSED)
            };
            let admitted = originating_fence(&original, &admitted)?;
            let current = originating_fence(row, &current)?;
            if !archive_numbered_seal::<()>(NumberedArchiveSeal::Fences { admitted, current }) {
                return Err(REFUSED);
            }
            Ok(())
        }
    }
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

#[cfg(test)]
mod original_seal_tests {
    use super::*;

    #[test]
    fn numbered_archive_keeps_the_exact_owner_origin_and_slot_evidence() {
        let mut lease = ActiveOpLease::successor(
            None,
            "archive-retirement".into(),
            MajorOpKind::RetireSandbox,
            "archive-worker".into(),
            1_000,
        )
        .unwrap();
        lease.op_fence = 3;
        let original_lease = mongodb::bson::serialize_to_document(&lease).unwrap();
        lease.op_fence = 8;
        let mut retained_lease = mongodb::bson::serialize_to_document(&lease).unwrap();
        retained_lease.insert("admitted_fence", 3_i64);
        let original = doc! {
            "_id": "archive-retirement-parent",
            "owner": "archive-owner",
            "op_lease": original_lease,
            "owner_slot_released": true,
        };
        let mut request = Request {
            format: 1,
            operation_id: "archive-fixture".into(),
            sandbox_id: "archive-retirement-parent".into(),
            expected_revision: 7,
            source_sha256: String::new(),
            retirement_intent_sha256: String::new(),
            home_identity: String::new(),
            cohort_sha256: String::new(),
            epoch: 1,
            roots: Vec::new(),
            exclusion_receipt: std::path::PathBuf::new(),
            exclusion_sha256: String::new(),
        };
        let source = mongodb::bson::serialize_to_vec(&original).unwrap();
        request.source_sha256 = digest(&source);
        let current = doc! {
            "owner": "archive-owner",
            "op_lease": &retained_lease,
            (ORIGINAL): { "source": binary(&source) },
        };
        assert_eq!(verify_original_seal(&current, &request), Ok(()));

        let mut foreign = current.clone();
        foreign.insert("owner", "other-owner");
        assert_eq!(verify_original_seal(&foreign, &request), Err(REFUSED));

        let mut foreign = current.clone();
        retained_lease.insert("admitted_fence", 4_i64);
        foreign.insert("op_lease", retained_lease);
        assert_eq!(verify_original_seal(&foreign, &request), Err(REFUSED));

        let mut unreleased = original;
        unreleased.insert("owner_slot_released", Bson::Int32(1));
        let malformed = mongodb::bson::serialize_to_vec(&unreleased).unwrap();
        request.source_sha256 = digest(&malformed);
        let mut wrong_slot = current;
        wrong_slot.insert(ORIGINAL, doc! {"source": binary(&malformed)});
        assert_eq!(verify_original_seal(&wrong_slot, &request), Err(REFUSED));
    }
}
