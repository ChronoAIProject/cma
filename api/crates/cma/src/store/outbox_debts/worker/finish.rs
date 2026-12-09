use super::*;

impl OutboxDebtStore {
    pub(crate) async fn finish_claim(
        &self,
        claim: &ClaimToken,
        outcome: AttemptResult,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        self.finish_claim_in_session(None, claim, outcome, now_ms)
            .await
    }

    pub(in crate::store::outbox_debts) async fn finish_claim_in_session(
        &self,
        mut tx: Option<&mut ClientSession>,
        claim: &ClaimToken,
        outcome: AttemptResult,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        if claim.expires_at_ms <= now_ms {
            return Ok(WriteDisposition::Superseded);
        }
        if let Some(invalid) = claim.invalid {
            if outcome != (AttemptResult::DeadLetter { error: invalid }) {
                return Err(WriterError::Invalid("invalid debt requires dead letter"));
            }
        }
        let mut filter = doc! {
            "_id": &claim.debt_key, "status": PENDING.as_str(),
            "$expr": {"$and": [
                {"$eq": ["$status", PENDING.as_str()]},
                {"$eq": [{"$type": "$claim_revision"}, "long"]},
                {"$eq": ["$claim_revision", signed(claim.revision)?]},
                exact_field("$claim", claim.stored_effect.get("claim")),
                {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
            ]},
        };
        restrict_effect(&mut filter, &claim.stored_effect);
        let attempts = integer(&claim.stored_effect, "attempts")?;
        if attempts == i64::MAX && !matches!(outcome, AttemptResult::DeadLetter { .. }) {
            return Err(WriterError::Invalid("debt attempt counter is exhausted"));
        }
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
        let (result, fields) = match outcome {
            AttemptResult::Settled { .. } | AttemptResult::SettledWithLateMintWatch { .. }
                if claim.settlement_blocked || claim.home.is_some() =>
            {
                return Err(WriterError::Invalid(
                    "debt requires qualified settlement evidence",
                ));
            }
            AttemptResult::ReservationSettled { finality } => {
                let Some(ClaimedHome::Reservation(original)) = claim.home.as_deref() else {
                    return Err(WriterError::Invalid("missing home reservation"));
                };
                validate_reservation_finality(original, &finality)?;
                (
                    SETTLED,
                    doc! {"settlement": {"at_ms": now_ms, "evidence_id": &finality.evidence_id,
                    "reservation_finality": encode(finality.as_ref())?}},
                )
            }
            AttemptResult::HomeGroupSettled { finality } => {
                if !matches!(claim.home.as_deref(), Some(ClaimedHome::Group(targets)) if valid_home_group_finality(targets, &finality))
                {
                    return Err(WriterError::Invalid("home group finality evidence"));
                }
                (
                    SETTLED,
                    doc! {"settlement": {"at_ms": now_ms, "evidence_id": &finality[0].evidence_id,
                    "home_group_finality": mongodb::bson::serialize_to_bson(&finality)
                        .map_err(|_| WriterError::Invalid("home group finality BSON"))?}},
                )
            }
            AttemptResult::Settled { evidence_id } => (
                SETTLED,
                crate::store::outbox_debts::late_mint_watch::settled_with_watch_fields(
                    &evidence_id,
                    None,
                    now_ms,
                )?,
            ),
            AttemptResult::SettledWithLateMintWatch { evidence_id, watch } => (
                SETTLED,
                crate::store::outbox_debts::late_mint_watch::settled_with_watch_fields(
                    &evidence_id,
                    Some(&watch),
                    now_ms,
                )?,
            ),
            // The eligible due time stays; a successor re-reads and qualifies.
            AttemptResult::Readmit { admission } => {
                let admission =
                    crate::store::outbox_debts::reauthorization::encode_admission(&admission)?;
                let mut fields =
                    doc! {"last_error": AttemptError::ReauthorizationRequired.as_str()};
                fields.insert(
                    crate::store::outbox_debts::reauthorization::ADMISSION,
                    admission,
                );
                (PENDING, fields)
            }
            // A held debt keeps its target, fence and due time outside
            // automatic discovery until an operator resumes it.
            AttemptResult::Hold { error } => {
                if error != AttemptError::ReauthorizationRequired {
                    return Err(WriterError::Invalid("hold reason"));
                }
                let hold = doc! {"reason": error.as_str(), "at_ms": now_ms};
                (PENDING, doc! {"last_error": error.as_str(), "hold": hold})
            }
            AttemptResult::Retry { .. } | AttemptResult::DeferMintQuiescence { .. }
                if claim.revision == i64::MAX as u64 || attempts == i64::MAX - 1 =>
            {
                (
                    OutboxStatus::DeadLetter,
                    doc! {"last_error": AttemptError::CounterExhausted.as_str()},
                )
            }
            AttemptResult::Retry {
                next_attempt_at_ms,
                error,
            } => {
                if next_attempt_at_ms <= now_ms {
                    return Err(WriterError::Invalid("retry due time"));
                }
                (
                    PENDING,
                    doc! {"next_attempt_at_ms": next_attempt_at_ms, "last_error": error.as_str()},
                )
            }
            AttemptResult::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            } => {
                if next_attempt_at_ms <= now_ms {
                    return Err(WriterError::Invalid("retry due time"));
                }
                let mut fields = doc! {
                    "next_attempt_at_ms": next_attempt_at_ms,
                    "last_error": AttemptError::Unavailable.as_str(),
                };
                if let Some(anchor_ms) = anchor_ms {
                    fields.insert("pending_activated_at_ms", anchor_ms);
                }
                (PENDING, fields)
            }
            AttemptResult::DeadLetter { error } => (
                OutboxStatus::DeadLetter,
                doc! {"last_error": error.as_str()},
            ),
        };
        let mut set = fields;
        set.insert("status", result.as_str());
        let mut unset = doc! {"claim": ""};
        if result == SETTLED {
            unset.insert("last_error", "");
        }
        let update = doc! {
            "$set": set, "$unset": unset, "$inc": {"attempts": i64::from(attempts < i64::MAX)},
        };
        if result == SETTLED && custody::credential(&claim.stored_effect) {
            // Custody settlement opens its own transaction; it must never nest.
            if tx.is_some() {
                return Err(WriterError::Invalid(
                    "credential custody settlement inside a caller transaction",
                ));
            }
            return self.settle_with_custody(filter, update, claim).await;
        }
        let changed = if let Some(session) = tx.as_deref_mut() {
            self.rows
                .update_one(filter, update)
                .session(session)
                .await?
        } else {
            self.rows.update_one(filter, update).await?
        };
        if changed.matched_count == 1 {
            if result == SETTLED {
                let _ = self
                    .mark_failed_home_released(tx, &claim.stored_effect)
                    .await;
            }
            Ok(WriteDisposition::Applied(result))
        } else {
            Ok(WriteDisposition::Superseded)
        }
    }
}
