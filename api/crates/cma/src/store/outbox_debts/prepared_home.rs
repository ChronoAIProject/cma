//! Durable `home_storage_release` outbox debt lifecycle for retiring prepared reservations.

use layer2_core::{
    sandbox::SandboxHome, warm_pool::SYSTEM_WARM_POOL_OWNER_ID, OutboxStatus, SandboxId, SubjectId,
};
use layer3_adapter::provider_request_digest;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use super::*;
use cma_sandbox_ops::outbox_settlement_rules::prepared_home_released;

pub(crate) fn prepared_home_release_origin(sandbox_id: &SandboxId) -> Origin {
    Origin {
        resource: DebtResource::Sandbox(sandbox_id.clone()),
        sandbox_id: sandbox_id.clone(),
        owner_id: SubjectId::new(SYSTEM_WARM_POOL_OWNER_ID),
        op_id: format!("retire-prepared:{}", sandbox_id.as_str()),
        op_fence: 1,
        write_fence: 1,
    }
}

pub(crate) fn prepared_home_release_intent(home: &SandboxHome) -> Option<PendingIntent> {
    let receipt = home.receipt.as_ref()?;
    let native = receipt.native_authority.as_ref()?;
    let allocation_id = native.claim.sandbox_name.as_ref()?.clone();
    Some(PendingIntent::HomeStorageRelease(Box::new(HomeTarget {
        allocation_id,
        allocation_uid: native.sandbox_uid.clone(),
        home: home.request.clone(),
        receipt: Some(receipt.clone()),
    })))
}

pub(crate) fn prepared_home_from_doc(row: &Document) -> Option<SandboxHome> {
    let home = row
        .get_document("record")
        .ok()?
        .get_document("payload")
        .ok()?
        .get_document("home")
        .ok()?;
    mongodb::bson::deserialize_from_document(home.clone()).ok()
}

fn settlement_evidence(debt_key: &str, target: &HomeTarget) -> Result<String, WriterError> {
    provider_request_digest(&("prepared_home_absent", debt_key, target))
        .map_err(|_| WriterError::Invalid("prepared home settlement evidence"))
}

impl OutboxDebtStore {
    /// Insert or preserve the deterministic `Pending` `home_storage_release` debt
    /// for a retiring unowned prepared reservation inside the caller's transaction.
    pub(crate) async fn upsert_prepared_home_release(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        home: &SandboxHome,
        now_ms: i64,
    ) -> Result<Option<InsertOutcome>, WriterError> {
        let Some(intent) = prepared_home_release_intent(home) else {
            return Ok(None);
        };
        let origin = prepared_home_release_origin(sandbox_id);
        self.put_pending(tx, &origin, &intent, None, now_ms, None)
            .await
            .map(Some)
    }

    pub(crate) async fn upsert_prepared_home_release_from_doc(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        row: &Document,
        now_ms: i64,
    ) -> Result<Option<InsertOutcome>, WriterError> {
        let Some(home) = prepared_home_from_doc(row) else {
            return Ok(None);
        };
        self.upsert_prepared_home_release(tx, sandbox_id, &home, now_ms)
            .await
    }

    /// Atomically settle (or record settled if created before debt admission) the
    /// `home_storage_release` debt once Claim, Sandbox, Pod and PVC absence is proven.
    pub(crate) async fn settle_prepared_home_release(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        home: &SandboxHome,
        now_ms: i64,
    ) -> Result<(), WriterError> {
        if !prepared_home_released(
            home.released,
            home.native_pool.as_ref().map(|native| native.cleaned),
        ) {
            return Err(WriterError::Invalid("unreleased prepared home"));
        }
        let Some(intent) = prepared_home_release_intent(home) else {
            return Ok(());
        };
        let PendingIntent::HomeStorageRelease(ref target) = intent else {
            return Err(WriterError::Invalid("prepared home intent"));
        };
        let origin = prepared_home_release_origin(sandbox_id);
        let (kind, payload) = intent.immutable_payload(&origin)?;
        let mut envelope = origin.envelope(kind)?;
        let key = string(&envelope, "_id")?.to_owned();
        envelope.insert("payload", payload);
        envelope.insert("source_guard", Bson::Null);
        let evidence_id = settlement_evidence(&key, target)?;
        let settlement = doc! { "at_ms": now_ms, "evidence_id": &evidence_id };
        if let Some(existing) = self.read(tx, &key).await? {
            if !same_identity(&existing, &envelope) {
                return Err(WriterError::DuplicateConflict);
            }
            return match status(&existing)? {
                SETTLED => Ok(()),
                PENDING => {
                    let updated = self
                        .rows
                        .update_one(
                            doc! {
                                "_id": &key,
                                "kind": kind.as_str(),
                                "status": PENDING.as_str(),
                            },
                            doc! {
                                "$set": {
                                    "status": SETTLED.as_str(),
                                    "settlement": settlement,
                                },
                                "$unset": { "claim": "", "last_error": "" },
                            },
                        )
                        .session(tx)
                        .await?;
                    if updated.matched_count != 1 {
                        return Err(WriterError::Superseded);
                    }
                    Ok(())
                }
                GUARD | OutboxStatus::DeadLetter => Err(WriterError::Superseded),
            };
        }
        envelope.extend(doc! {
            "status": SETTLED.as_str(),
            "created_at_ms": now_ms,
            "next_attempt_at_ms": now_ms,
            "pending_activated_at_ms": now_ms,
            "attempts": 1_i64,
            "settlement": settlement,
        });
        self.rows.insert_one(envelope).session(tx).await?;
        Ok(())
    }

    /// Lasting allocation fence for `SYSTEM_WARM_POOL_OWNER_ID` prepared homes.
    /// Fails closed if the Sandbox was adopted into `sandboxes` or is not retiring/retired.
    pub(super) async fn prepared_home_allocation_fence(
        &self,
        sandbox_id: &str,
    ) -> Result<HomeAllocationFence, WriterError> {
        if self
            .sandboxes
            .find_one(doc! { "_id": sandbox_id })
            .projection(doc! { "_id": 1 })
            .await?
            .is_some()
        {
            return Ok(HomeAllocationFence::Open);
        }
        let Some(row) = self
            .native_prepared
            .find_one(doc! {
                "_id": sandbox_id,
                "kind": "reservation",
                "record.ownership": Bson::Null,
            })
            .projection(doc! { "state": 1 })
            .await?
        else {
            return Ok(HomeAllocationFence::Missing);
        };
        Ok(
            if matches!(string(&row, "state")?, "retiring" | "retired") {
                HomeAllocationFence::Fenced
            } else {
                HomeAllocationFence::Open
            },
        )
    }
}

#[cfg(test)]
#[path = "prepared_home_tests.rs"]
mod tests;
