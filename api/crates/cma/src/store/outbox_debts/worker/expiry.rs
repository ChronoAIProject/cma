//! Revisit credential debts waiting on owner authority without reopening holds.

use super::custody::{parent_filter, sealed, CustodySettlement, PARENT_FENCE};
use super::*;
use crate::store::{
    finalize_retired_credential_custody, sandbox_credentials::retirement_expiry::retired_key_expiry,
};
use layer2_core::sandbox::key_expired_for_retirement;
use mongodb::Database;

use super::super::credential_expiry::{covered_key, ExpiryReceipt, EVIDENCE_PREFIX, RECEIPT};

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
    // formal: blocked — Page MongoDB, leaving unqualified rows pending. | retirement_expiry_keeps_custody_at_sixty_four_minutes
    pub(crate) async fn settle_expired_credentials(
        &self,
        buckets: &[u16],
        current: impl Fn(u16) -> bool + Sync,
        cursor: &mut Option<String>,
        limit: u16,
    ) -> Result<usize, WriterError> {
        if buckets.is_empty() || limit == 0 {
            return Ok(0);
        }
        let observed_at_ms = self.server_time_ms().await?;
        let mut filter = bucket_filter(buckets)?;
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
            if current(shard) {
                match self
                    .settle_expired_credential(id, shard, observed_at_ms, &current)
                    .await
                {
                    Ok(WriteDisposition::Applied(SETTLED)) => settled += 1,
                    Ok(_) => {}
                    Err(_) => tracing::warn!("Credential expiry settlement deferred"),
                }
            }
        }
        if examined < limit {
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
        self.commit_custody(
            readback,
            CustodySettlement::Expired(ExpirySettlement {
                filter,
                evidence,
                observed_at_ms,
                shard,
                current,
            }),
        )
        .await
    }

    // formal: blocked — Stage the compare, parent fence and exact custody in MongoDB. | retirement_expiry_two_workers_commit_custody_once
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
        restrict_effect(&mut exact, row);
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
        if !current(*shard) {
            return Ok(false);
        }
        let fenced = self
            .sandboxes
            .update_one(parent_filter(&debt), doc! {"$inc": {PARENT_FENCE: 1_i64}})
            .session(&mut *session)
            .await?;
        if fenced.matched_count != 1 {
            return Ok(false);
        }
        finalize_retired_credential_custody(
            session,
            database,
            &debt,
            debt.credential_issuance_authority.as_ref(),
        )
        .await?;
        if !current(*shard) {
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
        Ok(changed.matched_count == 1)
    }

    // formal: blocked — Qualify the MongoDB evidence before applying the domain rule. | retirement_expiry_without_bound_uses_ordinary_revocation
    async fn expiry_receipt(
        &self,
        session: &mut ClientSession,
        database: &Database,
        row: &Document,
        debt: &DebtCandidate,
        observed_at_ms: i64,
        checked_at_ms: i64,
    ) -> Result<Option<ExpiryReceipt>, WriterError> {
        if !matches!(debt.payload, DebtPayload::Credentials(_))
            || !debt.reauthorization_parked
            || optional_document(row, "hold")?.is_some_and(|hold| {
                hold.len() != 2
                    || hold.get_str("reason").ok()
                        != Some(AttemptError::ReauthorizationRequired.as_str())
                    || integer(hold, "at_ms").is_err()
            })
        {
            return Ok(None);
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
        if !sealed(parent.as_ref(), debt) {
            return Ok(None);
        }
        if let Some(source) = source_guard(row)? {
            let original = self
                .rows
                .find_one(doc! {"_id": source})
                .session(&mut *session)
                .await?;
            if !original
                .as_ref()
                .is_some_and(|old| linked_guard_matches(old, row).unwrap_or(false))
            {
                return Ok(None);
            }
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
