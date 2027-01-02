//! Transaction-local guard and atomic settlement for `PoolClaimCleanup` debts.
//!
//! Lease and cleanup guard transitions follow this order.
//! - Txn-1 inserts a `GuardPending` row alongside `pool_claim_leases` and `active_claims += 1`.
//! - Txn-2 adoption clears the guard (`GuardPending -> Settled`) in the same tx that deletes the lease.
//! - Abort activates cleanup (`GuardPending -> Pending`) without touching `active_claims`.
//! - Outbox settlement checks and deletes the claim lease, applies `$inc { active_claims: -1 }`
//!   and `outbox_debts -> Settled` in ONE snapshot transaction so adoption vs cleanup races can
//!   never double-decrement `active_claims`.

use cma_pools::{
    claim_cleanup_policy::{pool_claim_cleanup_step, PoolClaimCleanupStep, PoolClaimFinish},
    pool_claim_adopted_evidence, PoolClaimDetachError,
};
use layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID;
use mongodb::bson::{doc, Document};
use serde::{Deserialize, Serialize};

use super::*;
use crate::store::{
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use layer3_adapter::agent_sandbox::AbortedClaimCheckpoint;

mod rollback;
pub(crate) use rollback::RollbackClaimGuardState;

pub(crate) use cma_pools::POOL_CLAIM_ADOPTED_EVIDENCE;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PoolClaimCleanupPayload {
    pub claim_key: String,
    pub pool_id: String,
    pub claim_name: String,
    pub sandbox_id: String,
    pub is_prepared_refill: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_known_sandbox_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_known_sandbox_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_known_pvc_uid: Option<String>,
}

impl PoolClaimCleanupPayload {
    pub(crate) fn checkpoint(&self) -> AbortedClaimCheckpoint {
        AbortedClaimCheckpoint {
            claim_uid: self.claim_uid.clone(),
            sandbox_name: self.last_known_sandbox_name.clone(),
            sandbox_uid: self.last_known_sandbox_uid.clone(),
            pvc_uid: self.last_known_pvc_uid.clone(),
        }
    }

    pub(super) fn validate(&self, origin: &Origin) -> Result<(), WriterError> {
        if !matches!(origin.resource, DebtResource::Sandbox(_)) {
            return Err(WriterError::Invalid(
                "pool claim cleanup requires sandbox origin",
            ));
        }
        for value in [
            &self.claim_key,
            &self.pool_id,
            &self.claim_name,
            &self.sandbox_id,
        ] {
            nonempty(value)?;
        }
        if self.sandbox_id != origin.sandbox_id.as_str() {
            return Err(WriterError::Invalid("pool claim sandbox mismatch"));
        }
        if self.is_prepared_refill && origin.owner_id.as_str() != SYSTEM_WARM_POOL_OWNER_ID {
            return Err(WriterError::Invalid(
                "prepared refill must use system owner",
            ));
        }
        for value in [
            &self.claim_uid,
            &self.last_known_sandbox_name,
            &self.last_known_sandbox_uid,
            &self.last_known_pvc_uid,
        ]
        .into_iter()
        .flatten()
        {
            nonempty(value)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PoolClaimSettlement {
    pub disposition: WriteDisposition,
    /// Present iff this transaction deleted a live lease and decremented `active_claims` by 1.
    pub decremented_pool_id: Option<String>,
    /// True when bare-404 absence lacked durable send finality or matching Claim UID;
    /// the transaction aborted without settling so the outbox worker retries later.
    pub deferred_for_finality: bool,
}

fn core_pool_claim_matches(
    existing_row: &Document,
    expected_envelope: &Document,
    expected_payload: &PoolClaimCleanupPayload,
) -> bool {
    let envelope_matches = expected_envelope
        .iter()
        .filter(|(field, _)| field.as_str() != "payload")
        .all(|(field, value)| existing_row.get(field) == Some(value));
    if !envelope_matches {
        return false;
    }
    let Ok(stored_payload_doc) = existing_row.get_document("payload") else {
        return false;
    };
    let Ok(stored_payload) = decode::<PoolClaimCleanupPayload>(stored_payload_doc) else {
        return false;
    };
    stored_payload.claim_key == expected_payload.claim_key
        && stored_payload.pool_id == expected_payload.pool_id
        && stored_payload.claim_name == expected_payload.claim_name
        && stored_payload.sandbox_id == expected_payload.sandbox_id
        && stored_payload.is_prepared_refill == expected_payload.is_prepared_refill
}

impl OutboxDebtStore {
    pub(in crate::store) fn prepared_adoption_matches(row: &Document) -> bool {
        let Ok(Some(origin)) = super::settlement::native_origin(row) else {
            return false;
        };
        let Ok(payload) = row.get_document("payload") else {
            return false;
        };
        origin.owner_id.as_str() == SYSTEM_WARM_POOL_OWNER_ID
            && row.get_str("kind").ok() == Some(CompensationDebtKind::PoolClaimCleanup.as_str())
            && payload.get_bool("is_prepared_refill").ok() == Some(true)
            && payload.get_str("claim_key").ok()
                == Some(origin.key_tree().pool_claim_lease_key().as_str())
            && row
                .get_document("settlement")
                .and_then(|s| s.get_str("evidence_id"))
                .ok()
                == Some(POOL_CLAIM_ADOPTED_EVIDENCE)
    }

    /// Insert a `GuardPending` cleanup row inside the caller's Txn-1 snapshot transaction.
    pub(crate) async fn insert_pool_claim_guard(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        payload: &PoolClaimCleanupPayload,
        now_ms: i64,
    ) -> Result<(String, InsertOutcome), WriterError> {
        self.insert_pool_claim_guard_with_creator(tx, origin, payload, None, now_ms)
            .await
    }

    pub(crate) async fn insert_pool_claim_guard_with_creator(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        payload: &PoolClaimCleanupPayload,
        creator: Option<&str>,
        now_ms: i64,
    ) -> Result<(String, InsertOutcome), WriterError> {
        origin.validate()?;
        payload.validate(origin)?;
        let mut envelope = origin.envelope(CompensationDebtKind::PoolClaimCleanup)?;
        let debt_key = string(&envelope, "_id")?.to_owned();
        envelope.insert("payload", encode(payload)?);
        if let Some(existing) = self.read(tx, &debt_key).await? {
            if !core_pool_claim_matches(&existing, &envelope, payload) {
                return Err(WriterError::DuplicateConflict);
            }
            return Ok((debt_key, InsertOutcome::Existing(status(&existing)?)));
        }
        if let Some(creator) = creator {
            envelope.insert("refill_creator", creator);
        }
        envelope.extend(doc! {
            "status": GUARD.as_str(),
            "created_at_ms": now_ms,
            "next_attempt_at_ms": now_ms,
            "attempts": 0_i64,
        });
        self.rows.insert_one(envelope).session(tx).await?;
        Ok((debt_key, InsertOutcome::Inserted))
    }

    // formal: blocked — Decode the actual stored adoption receipt. | BSON | pool_claim_adopted_evidence checks the debt key, settled status and scalar evidence. | fast_claim_and_adoption_reject_malformed_storage_atomically
    pub(in crate::store) fn stored_pool_claim_adoption(debt_key: &str, row: &Document) -> bool {
        pool_claim_adopted_evidence(
            debt_key,
            row.get_str("_id").ok(),
            row.get_str("status").ok(),
            row.get_document("settlement")
                .and_then(|settlement| settlement.get_str("evidence_id"))
                .ok(),
        )
    }

    /// Clear `GuardPending -> Settled` inside the caller's Txn-2 adoption transaction.
    // formal: blocked — Settle an open claim guard or replay actual adoption evidence. | mongodb::ClientSession and BSON | pool_claim_adopted_evidence qualifies the Settled receipt and the same session performs the guarded write. | fast_claim_and_adoption_reject_malformed_storage_atomically
    pub(crate) async fn settle_pool_claim_guard_on_adopt(
        &self,
        tx: &mut ClientSession,
        debt_key: &str,
        now_ms: i64,
    ) -> Result<PoolClaimCleanupPayload, WriterError> {
        nonempty(debt_key)?;
        let row = self.read(tx, debt_key).await?.ok_or(WriterError::Missing)?;
        if super::worker::kind(&row)? != CompensationDebtKind::PoolClaimCleanup {
            return Err(WriterError::Invalid("expected pool claim cleanup guard"));
        }
        let current = status(&row)?;
        match current {
            GUARD => {}
            SETTLED if Self::stored_pool_claim_adoption(debt_key, &row) => {}
            _ => return Err(WriterError::Superseded),
        }
        let payload = decode::<PoolClaimCleanupPayload>(
            row.get_document("payload")
                .map_err(|_| WriterError::Invalid("pool claim cleanup payload"))?,
        )?;
        if current == GUARD {
            let updated = self
                .rows
                .update_one(
                    doc! {
                        "_id": debt_key,
                        "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                        "status": GUARD.as_str(),
                    },
                    doc! {
                        "$set": {
                            "status": SETTLED.as_str(),
                            "settlement": {
                                "at_ms": now_ms,
                                "evidence_id": POOL_CLAIM_ADOPTED_EVIDENCE,
                            },
                        }
                    },
                )
                .session(tx)
                .await?;
            if updated.matched_count != 1 {
                return Err(WriterError::Superseded);
            }
        }
        Ok(payload)
    }

    /// Activate `GuardPending -> Pending` when Phase B claim/adopt fails or aborts.
    ///
    /// NEVER deletes `pool_claim_leases` or decrements `active_claims`.
    pub(crate) async fn activate_pool_claim_guard_on_abort(
        &self,
        tx: &mut ClientSession,
        debt_key: &str,
        last_known_sandbox_name: Option<&str>,
        now_ms: i64,
    ) -> Result<GuardOutcome, WriterError> {
        nonempty(debt_key)?;
        let sanitized_name = match last_known_sandbox_name {
            Some(name) => {
                nonempty(name)?;
                Some(name)
            }
            None => None,
        };
        let row = self.read(tx, debt_key).await?.ok_or(WriterError::Missing)?;
        if super::worker::kind(&row)? != CompensationDebtKind::PoolClaimCleanup {
            return Err(WriterError::Invalid("expected pool claim cleanup guard"));
        }
        match status(&row)? {
            GUARD => {
                let mut set_doc = doc! {
                    "status": PENDING.as_str(),
                    "next_attempt_at_ms": now_ms,
                };
                if let Some(name) = sanitized_name {
                    set_doc.insert("payload.last_known_sandbox_name", name);
                }
                let updated = self
                    .rows
                    .update_one(
                        doc! {
                            "_id": debt_key,
                            "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                            "status": GUARD.as_str(),
                        },
                        doc! { "$set": set_doc },
                    )
                    .session(tx)
                    .await?;
                if updated.matched_count != 1 {
                    return Err(WriterError::Superseded);
                }
                Ok(GuardOutcome::Applied(PENDING))
            }
            PENDING => {
                if let Some(name) = sanitized_name {
                    let _ = self
                        .rows
                        .update_one(
                            doc! {
                                "_id": debt_key,
                                "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                                "status": PENDING.as_str(),
                                "claim": { "$exists": false },
                                "payload.last_known_sandbox_name": { "$exists": false },
                            },
                            doc! { "$set": { "payload.last_known_sandbox_name": name } },
                        )
                        .session(tx)
                        .await?;
                }
                Ok(GuardOutcome::Existing(PENDING))
            }
            other => Ok(GuardOutcome::Existing(other)),
        }
    }

    pub(super) async fn activate_abandoned_refill(
        &self,
        debt_key: &str,
        now_ms: i64,
    ) -> Result<(), WriterError> {
        let mut session = self.rows.client().start_session().await?;
        start_transaction(&mut session).await?;
        match self
            .activate_pool_claim_guard_on_abort(&mut session, debt_key, None, now_ms)
            .await
        {
            Ok(GuardOutcome::Applied(_)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(()),
                CommitOutcome::Retry(error)
                | CommitOutcome::Unknown(error)
                | CommitOutcome::Failed(error) => Err(error.into()),
            },
            Ok(_) => Ok(session.abort_guarded().await?),
            Err(error) => {
                let _ = session.abort_guarded().await;
                Err(error)
            }
        }
    }

    /// Atomically settle an outbox `PoolClaimCleanup` claim after K8s absence is proven.
    ///
    /// Runs outbox CAS settlement, verified lease deletion and
    /// `warm_pool_targets_v2.$inc { active_claims: -1 }` inside ONE snapshot transaction.
    pub(crate) async fn settle_pool_claim_cleanup_tx(
        &self,
        claim: &ClaimToken,
        claim_key: &str,
        evidence_id: &str,
        now_ms: i64,
    ) -> Result<PoolClaimSettlement, WriterError> {
        nonempty(claim_key)?;
        nonempty(evidence_id)?;
        if evidence_id.len() > 256 {
            return Err(WriterError::Invalid("settlement evidence id"));
        }
        // Schedule local decrements before taking a snapshot. The claimed
        // payload is only a scheduling hint, never the authority to release.
        let _pool_guard = match claim
            .stored_effect
            .get_document("payload")
            .and_then(|payload| payload.get_str("pool_id"))
        {
            Ok(pool) => Some(self.writes.lock_pool(pool).await),
            Err(_) => None,
        };
        let mut session = self.rows.client().start_session().await?;
        start_transaction(&mut session).await?;
        let tx_result = self
            .settle_pool_claim_cleanup_in_session(
                &mut session,
                claim,
                claim_key,
                evidence_id,
                now_ms,
            )
            .await;
        match tx_result {
            Ok(outcome)
                if !outcome.deferred_for_finality
                    && outcome.disposition == WriteDisposition::Applied(SETTLED) =>
            {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(outcome),
                    CommitOutcome::Retry(error)
                    | CommitOutcome::Unknown(error)
                    | CommitOutcome::Failed(error) => Err(WriterError::Mongo(error)),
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

    // formal: blocked — MongoDB ClientSession carries finality, finish status and the exact counter receipt into the settlement rules. | cold_claim_cleanup_defers_before_finish_and_keeps_a_superseded_lease
    async fn settle_pool_claim_cleanup_in_session(
        &self,
        session: &mut ClientSession,
        claim: &ClaimToken,
        claim_key: &str,
        evidence_id: &str,
        now_ms: i64,
    ) -> Result<PoolClaimSettlement, WriterError> {
        let settled_pool = self
            .verify_pool_claim_settlement_finality(session, claim, claim_key, evidence_id, now_ms)
            .await?;
        let finality = settled_pool.is_some();
        if pool_claim_cleanup_step(finality, PoolClaimFinish::NotAttempted)
            != PoolClaimCleanupStep::Finish
        {
            return Ok(PoolClaimSettlement {
                disposition: WriteDisposition::Superseded,
                decremented_pool_id: None,
                deferred_for_finality: true,
            });
        }
        let disposition = self
            .finish_claim_in_session(
                Some(session),
                claim,
                AttemptResult::Settled {
                    evidence_id: evidence_id.to_owned(),
                },
                now_ms,
            )
            .await?;
        let finish = match disposition {
            WriteDisposition::Applied(status) => PoolClaimFinish::Applied(status),
            WriteDisposition::Superseded => PoolClaimFinish::Superseded,
        };
        if pool_claim_cleanup_step(finality, finish) != PoolClaimCleanupStep::DeleteLease {
            return Ok(PoolClaimSettlement {
                disposition,
                decremented_pool_id: None,
                deferred_for_finality: false,
            });
        }
        let settled_pool =
            settled_pool.ok_or(WriterError::Invalid("missing settled pool identity"))?;
        let decremented_pool_id = self
            .pools
            .detach_cleanup_claim_in_session(session, claim_key, &settled_pool, now_ms)
            .await
            .map_err(detach_refusal)?;
        Ok(PoolClaimSettlement {
            disposition,
            decremented_pool_id,
            deferred_for_finality: false,
        })
    }
}

/// Keep each refusal of the lease detach under the outbox error it always had.
// formal: blocked — Map the refusals of the pool store to outbox errors. | mongodb::error::Error | The match names every variant, and the named test checks each text. | store::outbox_debts::pool_claim_guard::tests::every_detach_refusal_keeps_its_outbox_error
fn detach_refusal(refusal: PoolClaimDetachError) -> WriterError {
    match refusal {
        PoolClaimDetachError::Mongo(error) => WriterError::Mongo(error),
        PoolClaimDetachError::PoolIdType => WriterError::Invalid("stored string"),
        PoolClaimDetachError::PoolIdMalformed => {
            WriterError::Invalid("empty or malformed identity")
        }
        PoolClaimDetachError::DifferentPool => {
            WriterError::Invalid("pool claim cleanup lease does not belong to the settled pool")
        }
        PoolClaimDetachError::TargetUnmatched => {
            WriterError::Invalid("warm pool target missing or active_claims underflow")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_detach_refusal_keeps_its_outbox_error() {
        let driver = mongodb::error::Error::custom("driver");
        let WriterError::Mongo(kept) = detach_refusal(PoolClaimDetachError::Mongo(driver)) else {
            panic!("a driver error stays a driver error");
        };
        assert_eq!(kept.get_custom::<&str>(), Some(&"driver"));
        for (refusal, text) in [
            (PoolClaimDetachError::PoolIdType, "stored string"),
            (
                PoolClaimDetachError::PoolIdMalformed,
                "empty or malformed identity",
            ),
            (
                PoolClaimDetachError::DifferentPool,
                "pool claim cleanup lease does not belong to the settled pool",
            ),
            (
                PoolClaimDetachError::TargetUnmatched,
                "warm pool target missing or active_claims underflow",
            ),
        ] {
            assert!(
                matches!(detach_refusal(refusal), WriterError::Invalid(kept) if kept == text),
                "{text}"
            );
        }
    }
}
