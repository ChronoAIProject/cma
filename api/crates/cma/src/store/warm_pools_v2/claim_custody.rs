//! Custody checks for warm-pool claims made by a numbered cold Create.
//!
//! A cold Create may claim and adopt a v2 SandboxClaim only while its exact
//! executing operation holds the allocation fence. Journaled rollback
//! keeps the operation fence but leaves the executing phase. After that,
//! neither Txn-1 nor Txn-2 can commit, and the claim stays with its
//! `PoolClaimCleanup` guard until cleanup proves it absent.

use cma_core_store::create_rollback::create_allocation_dispatch::cold_allocation_dispatch_forms;
use cma_core_store::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{sandbox::lifecycle::OpExecPhase, OutboxStatus, SubjectId};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession,
};

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    outbox_debts::{GuardOutcome, InsertOutcome, POOL_CLAIM_ADOPTED_EVIDENCE},
    warm_pools_v2::{
        detached_home::{V2ClaimGuardRecord, V2_CLAIM_GUARD},
        MongoWarmPoolV2Store, WarmPoolV2StoreError,
    },
    work_schema::sandbox_phase_filter,
};

/// Build the named-allocation fence for an executing cold Create.
///
/// The fence accepts plain and journaled dispatch markers, just as the native pool
/// permit does, and refuses once the server deadline has passed.
pub(super) fn cold_claim_fence(ctx: &OperationContext) -> Result<Document, WarmPoolV2StoreError> {
    let markers = cold_allocation_dispatch_forms(ctx)
        .map_err(|_| WarmPoolV2StoreError::Invalid("cold_allocation_dispatch"))?;
    let phase = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)
        .map_err(|_| WarmPoolV2StoreError::Invalid("cold_allocation_fence"))?;
    Ok(doc! {"$and": [phase, {"$expr": {"$and": [
        {"$in": ["$op_create_allocation_dispatch", {"$literal": markers}]},
        {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
    ]}}]})
}

/// How Txn-1 may proceed once it has written or read the origin's cleanup guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClaimCustody {
    /// No earlier claim exists. Count a new lease under the new guard.
    Admit,
    /// The guarded claim is still in flight, or its adoption already committed.
    Replay,
}

/// Build the `sandboxes` guard predicate and `$set` mutation shared by the
/// sequential and `bulk_write` Txn-1 paths so both enforce identical fencing.
pub(super) fn claim_guard_sandbox_predicate_and_update(
    owner_id: &SubjectId,
    fence: &Document,
    guard: &V2ClaimGuardRecord,
) -> Result<(Document, Document), WarmPoolV2StoreError> {
    let guard_doc = bson::serialize_to_document(guard)
        .map_err(|_| WarmPoolV2StoreError::Invalid("v2_claim_guard_record"))?;
    let predicate = doc! {
        "$and": [
            fence.clone(),
            doc! {
                "owner": owner_id.as_str(),
                "$expr": {
                    "$or": [
                        { "$eq": [{ "$type": format!("${V2_CLAIM_GUARD}") }, "missing"] },
                        { "$eq": [format!("${V2_CLAIM_GUARD}"), { "$literal": &guard_doc }] },
                    ]
                },
            },
        ]
    };
    Ok((predicate, doc! { "$set": { V2_CLAIM_GUARD: guard_doc } }))
}

impl MongoWarmPoolV2Store {
    /// Take a fenced write on the parent Sandbox inside Txn-1 so a concurrent
    /// Phase R rollback cannot miss or race an authorized v2 Claim guard.
    pub(super) async fn record_claim_guard_on_sandbox(
        &self,
        tx: &mut ClientSession,
        ctx: &OperationContext,
        owner_id: &SubjectId,
        fence: &Document,
        guard: &V2ClaimGuardRecord,
    ) -> Result<(), WarmPoolV2StoreError> {
        let (predicate, mutation) =
            claim_guard_sandbox_predicate_and_update(owner_id, fence, guard)?;
        match transition_with_fence_where(
            &self.sandboxes,
            tx,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            predicate,
            mutation,
        )
        .await?
        {
            TransitionOutcome::Applied => Ok(()),
            TransitionOutcome::StaleFence => Err(WarmPoolV2StoreError::StaleFence),
            TransitionOutcome::Superseded => {
                match check_fence(
                    &self.sandboxes,
                    tx,
                    ctx.sandbox_id.as_str(),
                    ctx.lease.op_fence,
                )
                .await?
                {
                    FenceCheck::StaleFence => Err(WarmPoolV2StoreError::StaleFence),
                    FenceCheck::Current | FenceCheck::Superseded => {
                        Err(WarmPoolV2StoreError::Superseded)
                    }
                }
            }
        }
    }

    /// Allow a claim POST only while `PoolClaimCleanup` can still remove the claim.
    ///
    /// Adoption hands the claim to the Sandbox's detached authority, so a
    /// replay observes the same claim again without a second lease. Once
    /// cleanup is active or finished, this origin has no custody for another POST.
    pub(super) async fn claim_custody(
        &self,
        tx: &mut ClientSession,
        debt_key: &str,
        guard: &InsertOutcome,
        lease_held: bool,
    ) -> Result<ClaimCustody, WarmPoolV2StoreError> {
        let status = match guard {
            // A lease recorded before its guard regains custody in this transaction.
            InsertOutcome::Inserted if lease_held => return Ok(ClaimCustody::Replay),
            InsertOutcome::Inserted => return Ok(ClaimCustody::Admit),
            InsertOutcome::Existing(status) => *status,
        };
        let adopted = status == OutboxStatus::Settled
            && !lease_held
            && self.claim_adopted(tx, debt_key).await?;
        match status {
            OutboxStatus::GuardPending if lease_held => Ok(ClaimCustody::Replay),
            OutboxStatus::Settled if adopted => Ok(ClaimCustody::Replay),
            // Txn-1 writes guard and lease together; only settlement removes a lease.
            OutboxStatus::GuardPending => Err(WarmPoolV2StoreError::Conflict(
                "pool_claim_custody_mismatch",
            )),
            OutboxStatus::Pending | OutboxStatus::Settled | OutboxStatus::DeadLetter => {
                Err(WarmPoolV2StoreError::Conflict("pool_claim_custody_closed"))
            }
        }
    }

    async fn claim_adopted(
        &self,
        tx: &mut ClientSession,
        debt_key: &str,
    ) -> Result<bool, WarmPoolV2StoreError> {
        let database = self.client.database(&self.claim_leases.namespace().db);
        Ok(database
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(doc! {
                "_id": debt_key,
                "status": OutboxStatus::Settled.as_str(),
                "settlement.evidence_id": POOL_CLAIM_ADOPTED_EVIDENCE,
            })
            .projection(doc! { "_id": 1 })
            .session(&mut *tx)
            .await?
            .is_some())
    }

    #[cfg(test)]
    pub(in super::super) async fn tx_commit_prepared_adoption_impl(
        &self,
        claim_key: &str,
        debt_key: &str,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        if claim_key.is_empty() || debt_key.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("prepared_adopt_keys"));
        }
        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                self.detach_lease_and_clear_guard_in_session(tx, claim_key, debt_key, now_ms)
                    .await
            })
        })
        .await
    }

    pub(in super::super) async fn tx_activate_pool_claim_cleanup_on_abort_impl(
        &self,
        debt_key: &str,
        last_known_sandbox_name: Option<&str>,
        now_ms: i64,
    ) -> Result<GuardOutcome, WarmPoolV2StoreError> {
        if debt_key.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("debt_key"));
        }
        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                Ok(self
                    .outbox
                    .activate_pool_claim_guard_on_abort(
                        tx,
                        debt_key,
                        last_known_sandbox_name,
                        now_ms,
                    )
                    .await?)
            })
        })
        .await
    }
}
