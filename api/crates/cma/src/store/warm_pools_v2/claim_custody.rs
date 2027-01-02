//! Custody checks for warm-pool claims made by a numbered cold Create.
//!
//! A cold Create may claim and adopt a v2 SandboxClaim only while its exact
//! executing operation holds the allocation fence. Journaled rollback
//! keeps the operation fence but leaves the executing phase. After that,
//! neither Txn-1 nor Txn-2 can commit, and the claim stays with its
//! `PoolClaimCleanup` guard until cleanup proves it absent.

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_pools::{
    plan_pool_claim_custody, plan_pool_claim_parent_receipt, PoolClaimCustodyDecision,
    PoolClaimFenceReadback, PoolClaimParentDecision, PoolClaimParentReceipt, PoolClaimParentWrite,
};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{sandbox::lifecycle::OpExecPhase, OutboxStatus, SubjectId};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession,
};

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    outbox_debts::{GuardOutcome, InsertOutcome},
    sandbox_admission::atomic_create::cold_allocation_dispatch_forms,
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

/// Name the outcome of the parent write for the claim rule.
// formal: blocked — Keep each outcome of a fenced write under its own name. | cma_am_mongo_primitives::guarded::TransitionOutcome | The match names every variant, and the named test checks each. | store::warm_pools_v2::claim_txns::claim_custody::tests::every_parent_write_outcome_keeps_its_name
fn parent_receipt(outcome: TransitionOutcome) -> PoolClaimParentReceipt {
    match outcome {
        TransitionOutcome::Applied => PoolClaimParentReceipt::Applied,
        TransitionOutcome::StaleFence => PoolClaimParentReceipt::StaleFence,
        TransitionOutcome::Superseded => PoolClaimParentReceipt::Superseded,
    }
}

/// Name the fence read after a superseded write for the claim rule.
// formal: blocked — Keep each fence answer under its own name. | cma_am_mongo_primitives::guarded::FenceCheck | The match names every variant, and the named test checks each. | store::warm_pools_v2::claim_txns::claim_custody::tests::every_fence_answer_keeps_its_name
fn fence_readback(observed: FenceCheck) -> PoolClaimFenceReadback {
    match observed {
        FenceCheck::Current => PoolClaimFenceReadback::Current,
        FenceCheck::StaleFence => PoolClaimFenceReadback::StaleFence,
        FenceCheck::Superseded => PoolClaimFenceReadback::Superseded,
    }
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
        let result = transition_with_fence_where(
            &self.sandboxes,
            tx,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            predicate,
            mutation,
        )
        .await?;
        self.finish_claim_parent_write(tx, ctx, PoolClaimParentWrite::Guard, result)
            .await
    }

    /// Finish a fenced write on the parent Sandbox. Only a superseded guard write reads the fence again.
    // formal: blocked — Accept the parent write, or read its fence again and refuse it. | mongodb::ClientSession | cma_pools::plan_pool_claim_parent_receipt decides before and after the read, and every decision has its own arm. | store::warm_pools_v2::tests::claim_txn_tests::tx_claim_guard_rejects_stale_fence_and_expired_server_deadline
    pub(super) async fn finish_claim_parent_write(
        &self,
        tx: &mut ClientSession,
        ctx: &OperationContext,
        write: PoolClaimParentWrite,
        outcome: TransitionOutcome,
    ) -> Result<(), WarmPoolV2StoreError> {
        let receipt = parent_receipt(outcome);
        let plan = plan_pool_claim_parent_receipt(write, receipt, None);
        let plan = if plan == PoolClaimParentDecision::ReadFence {
            let observed = check_fence(
                &self.sandboxes,
                tx,
                ctx.sandbox_id.as_str(),
                ctx.lease.op_fence,
            )
            .await?;
            plan_pool_claim_parent_receipt(write, receipt, Some(fence_readback(observed)))
        } else {
            plan
        };
        match plan {
            PoolClaimParentDecision::Accept => Ok(()),
            PoolClaimParentDecision::RefuseStaleFence => Err(WarmPoolV2StoreError::StaleFence),
            PoolClaimParentDecision::RefuseSuperseded | PoolClaimParentDecision::ReadFence => {
                Err(WarmPoolV2StoreError::Superseded)
            }
        }
    }

    /// Allow a claim POST only while `PoolClaimCleanup` can still remove the claim.
    ///
    /// Adoption hands the claim to the Sandbox's detached authority, so a
    /// replay observes the same claim again without a second lease. Once
    /// cleanup is active or finished, this origin has no custody for another POST.
    // formal: blocked — MongoDB FindOne and ClientSession fetch the adopted evidence selected by plan_pool_claim_custody. | k1_rollback_after_adoption_keeps_settled_custody_without_readmitting_the_claim
    pub(super) async fn claim_custody(
        &self,
        tx: &mut ClientSession,
        debt_key: &str,
        guard: &InsertOutcome,
        lease_held: bool,
    ) -> Result<ClaimCustody, WarmPoolV2StoreError> {
        let existing_guard = match guard {
            InsertOutcome::Inserted => None,
            InsertOutcome::Existing(status) => Some(*status),
        };
        let plan = plan_pool_claim_custody(existing_guard, lease_held, None);
        let plan = if matches!(plan, PoolClaimCustodyDecision::ReadAdoption) {
            let adopted = self.claim_adopted(tx, debt_key).await?;
            plan_pool_claim_custody(existing_guard, lease_held, Some(adopted))
        } else {
            plan
        };
        match plan {
            PoolClaimCustodyDecision::Admit => Ok(ClaimCustody::Admit),
            PoolClaimCustodyDecision::Replay => Ok(ClaimCustody::Replay),
            PoolClaimCustodyDecision::Mismatch => Err(WarmPoolV2StoreError::Conflict(
                "pool_claim_custody_mismatch",
            )),
            PoolClaimCustodyDecision::ReadAdoption | PoolClaimCustodyDecision::Closed => {
                Err(WarmPoolV2StoreError::Conflict("pool_claim_custody_closed"))
            }
        }
    }

    // formal: blocked — Read the same debt in the caller session and qualify the stored key, status and settlement evidence. | k1_rollback_after_adoption_keeps_settled_custody_without_readmitting_the_claim
    async fn claim_adopted(
        &self,
        tx: &mut ClientSession,
        debt_key: &str,
    ) -> Result<bool, WarmPoolV2StoreError> {
        let database = self.client.database(&self.targets.namespace().db);
        let row = database
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(doc! { "_id": debt_key })
            .projection(doc! { "_id": 1, "status": 1, "settlement": 1 })
            .session(&mut *tx)
            .await?;
        Ok(row.as_ref().is_some_and(|row| {
            cma_pools::pool_claim_adopted_evidence(
                debt_key,
                row.get_str("_id").ok(),
                row.get_str("status").ok(),
                row.get_document("settlement")
                    .and_then(|settlement| settlement.get_str("evidence_id"))
                    .ok(),
            )
        }))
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
                self.detach_lease_and_clear_guard_in_session(tx, claim_key, debt_key, None, now_ms)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parent_write_outcome_keeps_its_name() {
        assert!(matches!(
            parent_receipt(TransitionOutcome::Applied),
            PoolClaimParentReceipt::Applied
        ));
        assert!(matches!(
            parent_receipt(TransitionOutcome::StaleFence),
            PoolClaimParentReceipt::StaleFence
        ));
        assert!(matches!(
            parent_receipt(TransitionOutcome::Superseded),
            PoolClaimParentReceipt::Superseded
        ));
    }

    #[test]
    fn every_fence_answer_keeps_its_name() {
        assert!(matches!(
            fence_readback(FenceCheck::Current),
            PoolClaimFenceReadback::Current
        ));
        assert!(matches!(
            fence_readback(FenceCheck::StaleFence),
            PoolClaimFenceReadback::StaleFence
        ));
        assert!(matches!(
            fence_readback(FenceCheck::Superseded),
            PoolClaimFenceReadback::Superseded
        ));
    }
}
