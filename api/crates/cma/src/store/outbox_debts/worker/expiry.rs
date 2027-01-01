//! Revisit credential debts waiting on owner authority without reopening holds.

use super::custody::{parent_filter, sealed, PARENT_FENCE};
use crate::store::{
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, transient_retry_delay,
        TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};
use cma_core_store::outbox_claim_storage::shard_scope;

#[path = "custody_policy.rs"]
mod custody_policy;
use custody_policy::{
    custody_abort, custody_commit, custody_readback, custody_stage, AbortStep, CommitStep,
    StageFailure, StageStep,
};
use super::*;
use crate::store::{
    finalize_retired_credential_custody, sandbox_credentials::retirement_expiry::retired_key_expiry,
};
use layer2_core::sandbox::key_expired_for_retirement;
use mongodb::Database;

#[path = "expiry_policy.rs"]
mod policy;
use policy::{
    count_expiry_settlement, expiry_receipt_allows, expiry_stage_allows, reset_expiry_cursor,
    scan_expiry_page, ExpiryReceiptCheck, ExpiryStageCheck,
};

use cma_sandbox_ops::outbox_records::credential_expiry::{
    covered_key, ExpiryReceipt, EVIDENCE_PREFIX, RECEIPT,
};

// formal: blocked — Select only debt waiting for reauthorization using a MongoDB predicate. | retirement_expiry_worker_closes_old_held_debt_without_owner
fn waiting_for_owner() -> Document {
    let reason = AttemptError::ReauthorizationRequired.as_str();
    doc! {
        "kind": CREDENTIAL.as_str(),
        "status": PENDING.as_str(),
        "last_error": reason,
        CREDENTIAL_ISSUANCE_AUTHORITY: {"$exists": true},
        LATE_MINT_WATCH_FIELD: {"$exists": false},
        "$or": [{"hold": {"$exists": false}}, {"hold.reason": reason}],
    }
}

pub(super) struct ExpirySettlement<'a> {
    filter: Document,
    evidence: String,
    observed_at_ms: i64,
    shard: u16,
    current: &'a (dyn Fn(u16) -> bool + Sync),
}

impl OutboxDebtStore {
    /// At most one page per patrol. Advance even over unqualified rows; a
    /// missing expiry must never hide another Sandbox's debt from the sweep.
    /// External retry times do not govern this independent custody check.
    // formal: blocked — Apply the expiry sweep decisions to each page. | mongodb::Cursor and the live shard callback | The cursor and callback supply fresh observations. | retirement_expiry_keeps_custody_at_sixty_four_minutes
    pub(crate) async fn settle_expired_credentials(
        &self,
        buckets: &[u16],
        current: impl Fn(u16) -> bool + Sync,
        cursor: &mut Option<String>,
        limit: u16,
    ) -> Result<usize, WriterError> {
        if !scan_expiry_page(buckets.len(), limit) {
            return Ok(0);
        }
        let observed_at_ms = self.server_time_ms().await?;
        known_shards(buckets)?;
        let mut filter = shard_scope(buckets);
        filter.extend(waiting_for_owner());
        filter.insert("$expr", claim_available(Bson::Int64(observed_at_ms)));
        if let Some(after) = cursor.as_ref() {
            filter.insert("_id", doc! {"$gt": after});
        }
        let mut candidates = self
            .rows
            .find(filter)
            .sort(doc! {"_id": 1})
            .projection(doc! {"_id": 1, "shard_id": 1})
            .limit(i64::from(limit))
            .await?;
        let (mut examined, mut settled) = (0, 0);
        while let Some(row) = candidates.next().await.transpose()? {
            let id = string(&row, "_id")?;
            *cursor = Some(id.to_owned());
            examined += 1;
            let shard = u16::try_from(integer(&row, "shard_id")?)
                .map_err(|_| WriterError::Invalid("credential expiry shard"))?;
            if expiry_stage_allows(ExpiryStageCheck::CurrentShard(current(shard))) {
                match self
                    .settle_expired_credential(id, shard, observed_at_ms, &current)
                    .await
                {
                    Ok(disposition) => {
                        let applied = match disposition {
                            WriteDisposition::Applied(status) => Some(status),
                            WriteDisposition::Superseded => None,
                        };
                        settled += usize::from(count_expiry_settlement(applied));
                    }
                    Err(_) => tracing::warn!("Credential expiry settlement deferred"),
                }
            }
        }
        if reset_expiry_cursor(examined, limit) {
            *cursor = None;
        }
        Ok(settled)
    }

    // formal: blocked — Commit custody and the receipt together under the MongoDB predicate. | retirement_expiry_two_workers_commit_custody_once
    async fn settle_expired_credential(
        &self,
        id: &str,
        shard: u16,
        observed_at_ms: i64,
        current: &(dyn Fn(u16) -> bool + Sync),
    ) -> Result<WriteDisposition, WriterError> {
        let evidence = format!("{EVIDENCE_PREFIX}{}", uuid::Uuid::new_v4());
        let readback = doc! {
            "_id": id, "status": SETTLED.as_str(), "claim": {"$exists": false},
            "settlement.evidence_id": &evidence,
        };
        let mut filter = waiting_for_owner();
        filter.extend(doc! {
            "_id": id, "shard_id": i32::from(shard),
            "$expr": {"$and": [
                claim_available(Bson::Document(doc! {"$toLong": "$$NOW"})),
                {"$gte": [{"$toLong": "$$NOW"}, observed_at_ms]},
            ]},
        });
        self.commit_expiry(
            readback,
            ExpirySettlement {
                filter,
                evidence,
                observed_at_ms,
                shard,
                current,
            },
        )
        .await
    }

    // formal: blocked — Apply the custody disposition at each transaction step. | mongodb::ClientSession and Collection::find_one | Guarded terminal commands and exact readback require the driver. | retirement_expiry_two_workers_commit_custody_once
    async fn commit_expiry(
        &self,
        readback: Document,
        settlement: ExpirySettlement<'_>,
    ) -> Result<WriteDisposition, WriterError> {
        let client = self.rows.client();
        let database = client.database(&self.rows.namespace().db);
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
            let retry = attempt + 1 < TRANSACTION_ATTEMPTS;
            let mut session = client.start_session().await?;
            start_transaction(&mut session).await?;
            let staged = self.stage_expiry(&mut session, &database, &settlement).await;
            match custody_stage(staged) {
                StageStep::Commit => {
                    match custody_commit(commit_transaction(&mut session).await, retry) {
                        CommitStep::Applied => return Ok(WriteDisposition::Applied(SETTLED)),
                        CommitStep::Retry => continue,
                        CommitStep::Readback(error) => {
                            let found = self
                                .rows
                                .find_one(readback)
                                .projection(doc! {"_id": 1})
                                .await?
                                .is_some();
                            custody_readback(found, error)?;
                            return Ok(WriteDisposition::Applied(SETTLED));
                        }
                        CommitStep::Failed(error) => return Err(error.into()),
                    }
                }
                StageStep::Abort(failure) => {
                    session.abort_guarded().await?;
                    let failure = failure.map(|error| match error {
                        WriterError::Superseded => StageFailure::Superseded,
                        WriterError::Mongo(ref source) if retry && is_transient(source) => {
                            StageFailure::Retryable(error)
                        }
                        _ => StageFailure::Failed(error),
                    });
                    match custody_abort(failure, retry) {
                        AbortStep::Superseded => return Ok(WriteDisposition::Superseded),
                        AbortStep::Retry => continue,
                        AbortStep::Failed(error) => return Err(error),
                    }
                }
            }
        }
        Err(WriterError::Invalid("custody settlement attempts"))
    }

    // formal: blocked — Stage a custody settlement under the expiry gates. | mongodb::ClientSession and Collection pipeline | The pipeline, writes and live shard observations must stay ordered. | retirement_expiry_two_workers_commit_custody_once
    pub(super) async fn stage_expiry(
        &self,
        session: &mut ClientSession,
        database: &Database,
        expiry: &ExpirySettlement<'_>,
    ) -> Result<bool, WriterError> {
        let ExpirySettlement {
            filter,
            evidence,
            observed_at_ms,
            shard,
            current,
        } = expiry;
        let mut rows = self
            .rows
            .aggregate([
                doc! {"$match": filter},
                doc! {"$project": {"debt": "$$ROOT", "checked_at_ms": {"$toLong": "$$NOW"}}},
            ])
            .session(&mut *session)
            .await?;
        let observation = rows.next(&mut *session).await.transpose()?;
        drop(rows);
        let Some(observation) = observation else {
            return Ok(false);
        };
        let checked_at_ms = integer(&observation, "checked_at_ms")?;
        let row = observation
            .get_document("debt")
            .map_err(|_| WriterError::Invalid("credential expiry debt"))?;
        let debt = candidate(row)?;
        let Some(receipt) = self
            .expiry_receipt(
                session,
                database,
                row,
                &debt,
                *observed_at_ms,
                checked_at_ms,
            )
            .await?
        else {
            return Ok(false);
        };
        let mut exact = filter.clone();
        restrict_effect(&mut exact, row, CANDIDATE_EFFECT_FIELDS);
        exact
            .get_document_mut("$expr")
            .expect("exact expiry predicate")
            .get_array_mut("$and")
            .expect("conjunctive expiry predicate")
            .extend([
                Bson::Document(exact_field("$claim", row.get("claim"))),
                Bson::Document(exact_field("$claim_revision", row.get("claim_revision"))),
                Bson::Document(exact_field("$hold", row.get("hold"))),
                Bson::Document(exact_field("$last_error", row.get("last_error"))),
                Bson::Document(exact_field(
                    "$next_attempt_at_ms",
                    row.get("next_attempt_at_ms"),
                )),
                Bson::Document(doc! {"$gte": [{"$toLong": "$$NOW"}, checked_at_ms]}),
            ]);
        if !expiry_stage_allows(ExpiryStageCheck::CurrentShard(current(*shard))) {
            return Ok(false);
        }
        let fenced = self
            .sandboxes
            .update_one(parent_filter(&debt), doc! {"$inc": {PARENT_FENCE: 1_i64}})
            .session(&mut *session)
            .await?;
        if !expiry_stage_allows(ExpiryStageCheck::ExactWrite(fenced.matched_count)) {
            return Ok(false);
        }
        finalize_retired_credential_custody(
            session,
            database,
            &debt,
            debt.credential_issuance_authority.as_ref(),
        )
        .await?;
        if !expiry_stage_allows(ExpiryStageCheck::CurrentShard(current(*shard))) {
            return Ok(false);
        }
        let changed = self
            .rows
            .update_one(
                exact,
                doc! {
                    "$set": {
                        "status": SETTLED.as_str(),
                        "settlement": {
                            "at_ms": checked_at_ms,
                            "evidence_id": evidence,
                            RECEIPT: encode(&receipt)?,
                        },
                    },
                    "$unset": {"claim": "", "last_error": "", "hold": ""},
                },
            )
            .session(&mut *session)
            .await?;
        Ok(expiry_stage_allows(ExpiryStageCheck::ExactWrite(
            changed.matched_count,
        )))
    }

    // formal: blocked — Read the evidence for the receipt gates and expiry rule. | mongodb::bson::Document and Collection::find_one | Decode the optional hold and read custody only when the preceding gate allows it. | retirement_expiry_without_bound_uses_ordinary_revocation
    async fn expiry_receipt(
        &self,
        session: &mut ClientSession,
        database: &Database,
        row: &Document,
        debt: &DebtCandidate,
        observed_at_ms: i64,
        checked_at_ms: i64,
    ) -> Result<Option<ExpiryReceipt>, WriterError> {
        if !expiry_receipt_allows(ExpiryReceiptCheck::Debt {
            credential: matches!(debt.payload, DebtPayload::Credentials(_)),
            parked: debt.reauthorization_parked,
        }) {
            return Ok(None);
        }
        if let Some(hold) = optional_document(row, "hold")? {
            if !expiry_receipt_allows(ExpiryReceiptCheck::Hold {
                fields: hold.len(),
                reauthorization: hold.get_str("reason").ok()
                    == Some(AttemptError::ReauthorizationRequired.as_str()),
                time_present: integer(hold, "at_ms").is_ok(),
            }) {
                return Ok(None);
            }
        }
        let Some(authority) = &debt.credential_issuance_authority else {
            return Ok(None);
        };
        let Some((key, issuance)) = covered_key(authority) else {
            return Ok(None);
        };
        let parent = self
            .sandboxes
            .find_one(parent_filter(debt))
            .session(&mut *session)
            .await?;
        if !expiry_receipt_allows(ExpiryReceiptCheck::SealedParent(sealed(
            parent.as_ref(),
            debt,
        ))) {
            return Ok(None);
        }
        let linked = if let Some(source) = source_guard(row)? {
            let original = self
                .rows
                .find_one(doc! {"_id": source})
                .session(&mut *session)
                .await?;
            Some(
                original
                    .as_ref()
                    .is_some_and(|old| {
                        linked_guard_matches(old, row, verify_stored_identity).unwrap_or(false)
                    }),
            )
        } else {
            None
        };
        if !expiry_receipt_allows(ExpiryReceiptCheck::LinkedGuard(linked)) {
            return Ok(None);
        }
        let expiry = retired_key_expiry(
            session,
            database,
            debt,
            &key.target,
            issuance,
            key.connection_ref.as_deref(),
        )
        .await?;
        Ok(expiry
            .filter(|_| key_expired_for_retirement(expiry, observed_at_ms, checked_at_ms))
            .map(|expiry_upper_bound_ms| ExpiryReceipt {
                key: key.target.clone(),
                issuance: issuance.clone(),
                expiry_upper_bound_ms,
                observed_at_ms,
            }))
    }
}
