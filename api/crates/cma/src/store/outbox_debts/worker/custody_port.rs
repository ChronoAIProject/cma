//! Bind outbox custody settlement to the original Mongo collections and session.

use super::*;
use crate::store::{
    finalize_retired_credential_custody,
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, transient_retry_delay, CommitOutcome,
        TRANSACTION_ATTEMPTS,
    },
    sandbox_transactions::atomic_retire::Seal,
    transaction_terminal::GuardedTerminal as _,
};
use cma_sandbox_ops::{
    outbox_custody::{self, OutboxCustodyPort},
    outbox_custody_rules::{CustodyCommit, CustodyInvalidPayload, CustodyStageAbort},
};

pub(super) const PARENT_FENCE: &str = "retirement_custody_fence";

pub(super) struct CustodyStore<'a>(pub(super) &'a OutboxDebtStore);

impl OutboxDebtStore {
    // formal: no decision — Bind the original claim, predicate, write and attempt cap.
    pub(super) async fn settle_with_custody(
        &self,
        filter: Document,
        update: Document,
        claim: &ClaimToken,
    ) -> Result<WriteDisposition, WriterError> {
        let result = outbox_custody::settle_custody(
            &CustodyStore(self),
            &filter,
            &update,
            claim,
            TRANSACTION_ATTEMPTS,
        )
        .await?;
        Ok(match result {
            outbox_custody::CustodySettlement::Applied => WriteDisposition::Applied(SETTLED),
            outbox_custody::CustodySettlement::Superseded => WriteDisposition::Superseded,
        })
    }
}

#[async_trait::async_trait]
impl OutboxCustodyPort for CustodyStore<'_> {
    type Transaction = ClientSession;
    type Claim = ClaimToken;
    type Debt = DebtCandidate;
    type Error = WriterError;

    // formal: no decision — Keep the shared transaction retry delay.
    async fn wait_before_attempt(&self, attempt: usize) {
        tokio::time::sleep(transient_retry_delay(attempt)).await;
    }

    // formal: no decision — Start the original guarded transaction.
    async fn begin(&self) -> Result<ClientSession, WriterError> {
        let mut session = self.0.rows.client().start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    // formal: no decision — Project the commit variants and preserve the original errors.
    async fn commit(&self, tx: &mut ClientSession) -> CustodyCommit<WriterError> {
        match commit_transaction(tx).await {
            CommitOutcome::Committed => CustodyCommit::Confirmed,
            CommitOutcome::Retry(error) => CustodyCommit::Retry(error.into()),
            CommitOutcome::Unknown(error) => CustodyCommit::Unknown(error.into()),
            CommitOutcome::Failed(error) => CustodyCommit::Failed(error.into()),
        }
    }

    // formal: no decision — Abort through the original cancellation-safe guard.
    async fn abort(&self, tx: &mut ClientSession) -> Result<(), WriterError> {
        Ok(tx.abort_guarded().await?)
    }

    // formal: no decision — Observe the exact stored settlement and current claim revision.
    async fn readback(&self, claim: &ClaimToken, evidence: &str) -> Result<bool, WriterError> {
        let settled = self
            .0
            .rows
            .find_one(doc! {
                "_id": &claim.debt_key, "status": SETTLED.as_str(),
                "claim_revision": signed(claim.revision)?, "claim": {"$exists": false},
                "settlement.evidence_id": evidence,
            })
            .projection(doc! {"_id": 1})
            .await?;
        Ok(settled.is_some())
    }

    // formal: no decision — Read the original claimed row in the same transaction.
    async fn claimed_row(
        &self,
        tx: &mut ClientSession,
        filter: &Document,
    ) -> Result<Option<Document>, WriterError> {
        Ok(self.0.rows.find_one(filter.clone()).session(tx).await?)
    }

    // formal: no decision — Decode through the existing stored candidate adapter.
    fn candidate(&self, row: &Document) -> Result<DebtCandidate, WriterError> {
        candidate(row)
    }

    // formal: no decision — Project the stored compensation kind.
    fn kind(&self, debt: &DebtCandidate) -> CompensationDebtKind {
        debt.kind
    }

    // formal: no decision — Project the original candidate's invalid payload tag.
    fn invalid_payload(&self, debt: &DebtCandidate) -> bool {
        matches!(debt.payload, DebtPayload::Invalid(_))
    }

    // formal: no decision — Keep the existing failed-Sandbox condition and Home release write.
    async fn mark_failed_home_released(
        &self,
        tx: &mut ClientSession,
        debt: &DebtCandidate,
    ) -> Result<(), WriterError> {
        let mut filter = parent_filter(debt);
        filter.extend(doc! {"status": "failed", "retired_at": Bson::Null});
        self.0
            .rows
            .client()
            .database(&self.0.rows.namespace().db)
            .collection::<Document>("sandboxes")
            .update_one(filter, doc! {"$set": {"op_home_released": true}})
            .session(tx)
            .await?;
        Ok(())
    }

    // formal: no decision — Read the exact parent with the same transaction and identity.
    async fn credential_parent(
        &self,
        tx: &mut ClientSession,
        debt: &DebtCandidate,
    ) -> Result<Option<Document>, WriterError> {
        Ok(self
            .0
            .rows
            .client()
            .database(&self.0.rows.namespace().db)
            .collection::<Document>("sandboxes")
            .find_one(parent_filter(debt))
            .session(tx)
            .await?)
    }

    // formal: no decision — Read the same supplemental parent outside the settlement transaction.
    async fn supplemental_parent(
        &self,
        debt: &DebtCandidate,
    ) -> Result<Option<Document>, WriterError> {
        Ok(self
            .0
            .rows
            .client()
            .database(&self.0.rows.namespace().db)
            .collection::<Document>("sandboxes")
            .find_one(parent_filter(debt))
            .await?)
    }

    // formal: blocked — Decode and authorize through the original retirement seal.
    fn authorizes_credential(&self, parent: Option<&Document>, debt: &DebtCandidate) -> bool {
        sealed(parent, debt)
    }

    // formal: no decision — Increment the original parent's custody fence in the same session.
    async fn fence_credential_parent(
        &self,
        tx: &mut ClientSession,
        debt: &DebtCandidate,
    ) -> Result<u64, WriterError> {
        let fenced = self
            .0
            .rows
            .client()
            .database(&self.0.rows.namespace().db)
            .collection::<Document>("sandboxes")
            .update_one(parent_filter(debt), doc! {"$inc": {PARENT_FENCE: 1_i64}})
            .session(tx)
            .await?;
        Ok(fenced.matched_count)
    }

    // formal: no decision — Finalize the candidate's original credential authority with its session.
    async fn finalize_credential(
        &self,
        tx: &mut ClientSession,
        debt: &DebtCandidate,
    ) -> Result<(), WriterError> {
        let database = self.0.rows.client().database(&self.0.rows.namespace().db);
        finalize_retired_credential_custody(
            tx,
            &database,
            debt,
            debt.credential_issuance_authority.as_ref(),
        )
        .await
    }

    // formal: no decision — Use the unchanged settlement predicates and update.
    async fn write_settlement(
        &self,
        tx: &mut ClientSession,
        filter: &Document,
        update: &Document,
    ) -> Result<u64, WriterError> {
        let changed = self
            .0
            .rows
            .update_one(filter.clone(), update.clone())
            .session(tx)
            .await?;
        Ok(changed.matched_count)
    }

    // formal: blocked — Project original driver transient classification without changing the error.
    fn abort_observation(&self, error: WriterError, retry: bool) -> CustodyStageAbort<WriterError> {
        match error {
            WriterError::Superseded => CustodyStageAbort::Superseded,
            WriterError::Mongo(ref cause) if retry && is_transient(cause) => {
                CustodyStageAbort::Transient(error)
            }
            error => CustodyStageAbort::Failed(error),
        }
    }

    // formal: no decision — Render the original label for the proved invalid payload case.
    fn invalid_payload_error(&self, changed: CustodyInvalidPayload) -> WriterError {
        WriterError::Invalid(match changed {
            CustodyInvalidPayload::Home => "claimed Home debt changed before settlement",
            CustodyInvalidPayload::Credential => {
                "claimed credential debt changed before settlement"
            }
        })
    }

    // formal: no decision — Return the original evidence decoding error.
    fn invalid_evidence(&self) -> WriterError {
        WriterError::Invalid("settlement evidence id")
    }

    // formal: no decision — Return the original exhausted attempts error.
    fn exhausted(&self) -> WriterError {
        WriterError::Invalid("custody settlement attempts")
    }

    // formal: no decision — Return the original fence loss error.
    fn superseded(&self) -> WriterError {
        WriterError::Superseded
    }
}

// formal: no decision — Build the original exact parent scope for the observed candidate.
pub(super) fn parent_filter(debt: &DebtCandidate) -> Document {
    doc! {"_id": &debt.sandbox_id, "owner": debt.owner_id.as_str()}
}

/// Whether the owning Sandbox's exact retirement seal names this debt. A
/// parent without a seal never qualifies another lifecycle's credential debt.
pub(super) fn sealed(parent: Option<&Document>, debt: &DebtCandidate) -> bool {
    parent.is_some_and(|parent| {
        Seal::read_snapshot(parent)
            .is_ok_and(|(_, _, seal)| seal.authorizes_credential_debt(parent, debt))
    })
}
