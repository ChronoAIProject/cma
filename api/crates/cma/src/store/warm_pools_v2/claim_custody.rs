//! Custody predicates for Op 1B claims under K1's numbered cold Create.
//!
//! A cold Create may claim and adopt a v2 SandboxClaim only while its exact
//! executing operation holds the B2 allocation fence. K1's journaled rollback
//! keeps the operation fence but leaves the executing phase. After that,
//! neither Txn-1 nor Txn-2 can commit, and the claim stays with its
//! `PoolClaimCleanup` guard until cleanup proves it absent.

use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{sandbox::lifecycle::OpExecPhase, OutboxStatus};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    outbox_debts::{InsertOutcome, POOL_CLAIM_ADOPTED_EVIDENCE},
    sandbox_admission::atomic_create::cold_allocation_dispatch_forms,
    warm_pools_v2::{MongoWarmPoolV2Store, WarmPoolV2StoreError},
    work_schema::sandbox_phase_filter,
};

/// K1's B2 named-allocation fence for the executing cold Create.
///
/// It accepts the plain and the journaled dispatch marker, as K1's native pool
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

impl MongoWarmPoolV2Store {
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
}
