//! Phase R rollback activation and durable identity checkpointing for `PoolClaimCleanup`.

use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer3_adapter::agent_sandbox::AbortedClaimCheckpoint;
use mongodb::{
    bson::{doc, Bson, Document},
    options::WriteConcern,
};

use super::{
    commit_transaction, decode, encode, nonempty, signed, start_transaction, status, string,
    ClaimToken, CommitOutcome, CompensationDebtKind, FenceCheck, OutboxDebtStore, OutboxStatus,
    PoolClaimCleanupPayload, WriterError, GUARD, PENDING, POOL_CLAIM_ADOPTED_EVIDENCE, SETTLED,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    transaction_terminal::GuardedTerminal as _,
    warm_pools_v2::detached_home::{V2ClaimGuardRecord, DETACHED_AUTHORITY, V2_CLAIM_GUARD},
    work_schema::sandbox_phase_filter,
};
use cma_am_mongo_primitives::guarded::check_fence;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RollbackClaimGuardState {
    NotCurrent,
    ActivatedPending,
    Pending,
    Settled { evidence_id: String },
}

impl OutboxDebtStore {
    /// Persist newly discovered Claim and descendant identities on the claimed
    /// `PoolClaimCleanup` debt with majority write concern BEFORE any provider DELETE.
    pub(crate) async fn checkpoint_pool_claim_cleanup(
        &self,
        claim: &ClaimToken,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> Result<bool, WriterError> {
        let mut filter = doc! {
            "_id": &claim.debt_key,
            "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
            "status": PENDING.as_str(),
            "claim_revision": signed(claim.revision)?,
            "claim.member": &claim.member,
            "claim.expires_at_ms": claim.expires_at_ms,
        };
        let mut set_doc = Document::new();
        for (field, value) in [
            ("payload.claim_uid", &checkpoint.claim_uid),
            ("payload.last_known_sandbox_name", &checkpoint.sandbox_name),
            ("payload.last_known_sandbox_uid", &checkpoint.sandbox_uid),
            ("payload.last_known_pvc_uid", &checkpoint.pvc_uid),
        ] {
            if let Some(value) = value {
                nonempty(value)?;
                filter.insert(field, doc! { "$in": [Bson::Null, value] });
                set_doc.insert(field, value);
            }
        }
        if set_doc.is_empty() {
            return Ok(true);
        }
        let updated = self
            .rows
            .update_one(filter, doc! { "$set": set_doc })
            .write_concern(WriteConcern::majority())
            .await?;
        Ok(updated.matched_count == 1)
    }

    /// Under the current Phase R fence in ONE transaction, activate only the
    /// exact matching `PoolClaimCleanup` debt and claim key, or observe its state.
    pub(crate) async fn activate_and_check_rollback_pool_claim_guard(
        &self,
        ctx: &OperationContext,
        guard: &V2ClaimGuardRecord,
        now_ms: i64,
    ) -> Result<RollbackClaimGuardState, WriterError> {
        nonempty(&guard.debt_key)?;
        nonempty(&guard.claim_key)?;
        nonempty(&guard.claim_name)?;
        let phase = sandbox_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)
            .map_err(|_| WriterError::Invalid("rollback phase filter"))?;
        let guard_doc = encode(guard)?;
        let mut session = self.rows.client().start_session().await?;
        start_transaction(&mut session).await?;
        let tx_result = async {
            if check_fence(
                &self.sandboxes,
                &mut session,
                ctx.sandbox_id.as_str(),
                ctx.lease.op_fence,
            )
            .await?
                != FenceCheck::Current
            {
                return Ok(RollbackClaimGuardState::NotCurrent);
            }
            let parent_match = self
                .sandboxes
                .find_one(doc! { "$and": [
                    phase,
                    doc! {
                        V2_CLAIM_GUARD: &guard_doc,
                        DETACHED_AUTHORITY: { "$exists": false },
                    },
                ] })
                .projection(doc! { "_id": 1 })
                .session(&mut session)
                .await?;
            if parent_match.is_none() {
                return Ok(RollbackClaimGuardState::NotCurrent);
            }
            let Some(row) = self.read(&mut session, &guard.debt_key).await? else {
                return Err(WriterError::Missing);
            };
            if super::super::worker::kind(&row)? != CompensationDebtKind::PoolClaimCleanup
                || string(&row, "sandbox_id")? != ctx.sandbox_id.as_str()
            {
                return Err(WriterError::Invalid("pool claim guard sandbox mismatch"));
            }
            let stored: PoolClaimCleanupPayload = decode(
                row.get_document("payload")
                    .map_err(|_| WriterError::Invalid("pool claim guard payload missing"))?,
            )?;
            if stored.claim_key != guard.claim_key || stored.claim_name != guard.claim_name {
                return Err(WriterError::Invalid("pool claim guard key mismatch"));
            }
            match status(&row)? {
                GUARD => {
                    self.activate_pool_claim_guard_on_abort(
                        &mut session,
                        &guard.debt_key,
                        None,
                        now_ms,
                    )
                    .await?;
                    Ok(RollbackClaimGuardState::ActivatedPending)
                }
                SETTLED => {
                    let evidence_id = row
                        .get_document("settlement")
                        .ok()
                        .and_then(|s| s.get_str("evidence_id").ok())
                        .unwrap_or_default()
                        .to_owned();
                    if evidence_id.is_empty() || evidence_id == POOL_CLAIM_ADOPTED_EVIDENCE {
                        return Ok(RollbackClaimGuardState::NotCurrent);
                    }
                    Ok(RollbackClaimGuardState::Settled { evidence_id })
                }
                PENDING | OutboxStatus::DeadLetter => Ok(RollbackClaimGuardState::Pending),
            }
        }
        .await;
        match tx_result {
            Ok(state @ RollbackClaimGuardState::ActivatedPending) => {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(state),
                    CommitOutcome::Retry(e)
                    | CommitOutcome::Unknown(e)
                    | CommitOutcome::Failed(e) => Err(WriterError::Mongo(e)),
                }
            }
            Ok(other) => {
                session.abort_guarded().await?;
                Ok(other)
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                Err(error)
            }
        }
    }
}
