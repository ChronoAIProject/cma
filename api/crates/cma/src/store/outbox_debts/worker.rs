//! Claim, attempt and count the pending debts on the original collections and the caller's session.

use super::*;
use cma_core_store::{
    outbox_claim_storage::{debt_inventory, ClaimRows},
    outbox_debt_state::counters_exhausted,
    outbox_debt_storage::write_finished_claim,
    outbox_effect_match::finish_claim_filter,
};
use cma_sandbox_ops::{
    outbox_candidate::CANDIDATE_EFFECT_FIELDS,
    outbox_custody::{claimed_custody_write_route, unlinked_supplement},
    outbox_custody_rules::{custody_write_matched, CustodyWriteRoute},
    outbox_debt_claim::{
        attempt_counters, attempt_fields, attempt_update, claim_debt, claim_token, known_shards,
        page_is_read, read_inventory, DebtClaimWrite,
    },
};

use futures_util::StreamExt as _;

use super::fields::{read_claim_metadata, stored_attempts};
use super::row_state::{decode_payload, linked_guard_matches, source_guard};
use super::verify_stored_identity;
use cma_sandbox_ops::outbox_records::candidate;
use cma_core_store::outbox_effect_match::{exact_field, restrict_effect};

#[path = "worker/custody_port.rs"]
mod custody;
mod expiry;
#[path = "worker/refill_recovery_port.rs"]
mod refill_recovery;
// The operator resume writer has no Wave 2 production surface yet.
#[cfg(test)]
mod hold;

// Keep the original expiry scan predicate for missing, malformed and elapsed claim ends.
fn claim_available(now: Bson) -> Document {
    doc! {"$or": [
        {"$not": [{"$in": [{"$type": "$claim.expires_at_ms"}, ["int", "long"]]}]},
        {"$lte": ["$claim.expires_at_ms", now]},
    ]}
}

impl OutboxDebtStore {
    // formal: no decision — Bind the membership rows of the same database.
    fn members(&self) -> Collection<Document> {
        self.rows
            .client()
            .database(&self.rows.namespace().db)
            .collection(crate::store::agent_ownership::MEMBERS)
    }

    // formal: blocked — Read one page of due debts that outbox_claim_rules::outbox_page admits, and check each row as it is read. | MongoDB driver | The driver call is outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_stale_claim_cannot_publish
    pub(crate) async fn due_in(
        &self,
        buckets: &[u16],
        now_ms: i64,
        limit: u16,
    ) -> Result<Vec<DebtCandidate>, WriterError> {
        if !page_is_read(buckets, limit)? {
            return Ok(Vec::new());
        }
        let members = self.members();
        let ended = crate::store::agent_ownership::terminated_incarnation_filter();
        let rows = ClaimRows {
            debts: &self.rows,
            members: &members,
            ended: &ended,
        };
        // Without an answer about the members, their debts stay claimed until the claims expire.
        let holders = rows
            .ended_holders(buckets, now_ms)
            .await
            .unwrap_or_default();
        let mut due = rows.due(buckets, now_ms, &holders, limit).await?;
        let mut candidates = Vec::new();
        while let Some(row) = due.next().await.transpose()? {
            let found = self.checked_candidate(&row).await?;
            candidates.push(found.with_counters_checked());
        }
        Ok(candidates)
    }

    async fn checked_candidate(&self, row: &Document) -> Result<DebtCandidate, WriterError> {
        let mut result = candidate(row)?;
        if !matches!(result.payload, DebtPayload::Invalid(_)) {
            if let Some(key) = source_guard(row)? {
                let source = self.rows.find_one(doc! {"_id": key}).await?;
                if source.as_ref().is_none_or(|source| {
                    !linked_guard_matches(source, row, verify_stored_identity).unwrap_or(false)
                }) {
                    result.payload = DebtPayload::Invalid(AttemptError::InvalidPayload);
                }
            }
            if unlinked_supplement(&custody::CustodyStore(self), row, &result).await? {
                result.payload = DebtPayload::Invalid(AttemptError::InvalidPayload);
            }
        }
        Ok(result)
    }

    // formal: no decision — Send the claim to Sandbox Ops and read the taken row back.
    pub(crate) async fn claim_in(
        &self,
        candidate: &DebtCandidate,
        member: &str,
        now_ms: i64,
        expires_at_ms: i64,
    ) -> Result<ClaimOutcome, WriterError> {
        let members = self.members();
        let ended = crate::store::agent_ownership::terminated_incarnation_filter();
        let rows = ClaimRows {
            debts: &self.rows,
            members: &members,
            ended: &ended,
        };
        Ok(
            match claim_debt(rows, candidate, member, now_ms, expires_at_ms).await? {
                DebtClaimWrite::Taken { row, revision } => {
                    let claimed = self.checked_candidate(&row).await?;
                    let token = claim_token(candidate, claimed, member, revision, expires_at_ms)?;
                    ClaimOutcome::Claimed(token)
                }
                DebtClaimWrite::Isolated => ClaimOutcome::Isolated(AttemptError::CounterExhausted),
                DebtClaimWrite::Superseded => ClaimOutcome::Superseded,
            },
        )
    }

    // formal: no decision — Write the end of an attempt without a transaction of the caller.
    pub(crate) async fn finish_claim(
        &self,
        claim: &ClaimToken,
        outcome: AttemptResult,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        self.finish_claim_in_session(None, claim, outcome, now_ms)
            .await
    }

    // formal: blocked — Check the claim with outbox_attempt_rules::attempt_admission, read its guard once more, then write the end that outbox_attempt_rules::attempt_end chooses. | MongoDB driver | The driver calls and their session are outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_stale_claim_cannot_publish
    pub(super) async fn finish_claim_in_session(
        &self,
        mut tx: Option<&mut ClientSession>,
        claim: &ClaimToken,
        outcome: AttemptResult,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        let Some(counters) = attempt_counters(claim, &outcome, now_ms)? else {
            return Ok(WriteDisposition::Superseded);
        };
        let filter = finish_claim_filter(
            &claim.debt_key,
            counters.revision,
            &claim.stored_effect,
            CANDIDATE_EFFECT_FIELDS,
        );
        if !matches!(outcome, AttemptResult::DeadLetter { .. })
            && claim.stored_effect.get_str("source_guard").is_ok()
        {
            let row = if let Some(session) = tx.as_deref_mut() {
                self.rows.find_one(filter.clone()).session(session).await?
            } else {
                self.rows.find_one(filter.clone()).await?
            };
            let Some(row) = row else {
                return Ok(WriteDisposition::Superseded);
            };
            if matches!(
                self.checked_candidate(&row).await?.payload,
                DebtPayload::Invalid(_)
            ) {
                return Err(WriterError::Invalid(
                    "linked debt no longer has valid guard authority",
                ));
            }
        }
        let (result, fields) = attempt_fields(claim, counters, outcome, now_ms)?;
        let update = attempt_update(result, fields, counters.attempts);
        match claimed_custody_write_route(result, &claim.stored_effect, tx.is_some()) {
            CustodyWriteRoute::CallerTransaction => {
                return Err(WriterError::Invalid(
                    "custody settlement inside a caller transaction",
                ));
            }
            CustodyWriteRoute::StartCustody => {
                return self.settle_with_custody(filter, update, claim).await;
            }
            CustodyWriteRoute::Ordinary => {}
        }
        let matched = write_finished_claim(&self.rows, filter, update, tx).await?;
        if custody_write_matched(matched) {
            Ok(WriteDisposition::Applied(result))
        } else {
            Ok(WriteDisposition::Superseded)
        }
    }

    #[cfg(test)]
    pub(crate) async fn inventory(
        &self,
        buckets: &[u16],
    ) -> Result<Vec<OutboxInventory>, WriterError> {
        self.inventory_for_statuses(
            buckets,
            &["pending", "guard_pending", "settled", "dead_letter"],
        )
        .await
    }

    // formal: no decision — Count every status but the settled one.
    pub(crate) async fn unsettled_inventory(
        &self,
        buckets: &[u16],
    ) -> Result<Vec<OutboxInventory>, WriterError> {
        self.inventory_for_statuses(buckets, &["pending", "guard_pending", "dead_letter"])
            .await
    }

    // formal: no decision — Check the shards, then read each group as it is counted.
    async fn inventory_for_statuses(
        &self,
        buckets: &[u16],
        statuses: &[&str],
    ) -> Result<Vec<OutboxInventory>, WriterError> {
        known_shards(buckets)?;
        let mut groups = debt_inventory(&self.rows, buckets, statuses).await?;
        let mut inventory = Vec::new();
        while let Some(group) = groups.next().await.transpose()? {
            inventory.push(read_inventory(&group)?);
        }
        Ok(inventory)
    }
}

// formal: no decision — Forward the row with the application's two checks.
fn candidate(row: &Document) -> Result<DebtCandidate, WriterError> {
    candidate::candidate(row, super::ROW_CHECKS)
}

/// Validate a migrated credential debt before a store caller counts it as evidence.
pub(in crate::store) fn decode_migrated_credential(
    row: &Document,
) -> Result<DebtPayload, WriterError> {
    let payload = decode_payload(row, CREDENTIAL, None)?;
    verify_stored_identity(row)?;
    if status(row)? == PENDING {
        let claim = read_claim_metadata(row);
        if !claim.valid {
            return Err(WriterError::Invalid("stored debt claim metadata"));
        }
        if counters_exhausted(stored_attempts(row)?, claim.revision) {
            return Err(WriterError::Invalid("stored debt counters exhausted"));
        }
    }
    Ok(payload)
}
