use super::*;

use futures_util::StreamExt as _;

use super::claim_metadata::{counters_exhausted, stored_attempts, ClaimMetadata};
pub(super) use super::home_state::valid_home_group_finality;
use super::row_state::{
    decode_payload, linked_guard_matches, source_guard, validate_reservation_finality,
};
use super::settlement::{fence, verify_stored_identity};
use candidate::candidate;
use layer2_core::SHARD_BUCKET_COUNT;
use mongodb::options::ReturnDocument;

mod candidate;
mod custody;
mod refill_recovery;
// The operator resume writer has no Wave 2 production surface yet.
#[cfg(test)]
mod hold;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ClaimedHome {
    Reservation(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
    Group(Vec<HomeReleaseTarget>),
}

fn bucket_filter(buckets: &[u16]) -> Result<Document, WriterError> {
    if buckets.iter().any(|bucket| *bucket >= SHARD_BUCKET_COUNT) {
        return Err(WriterError::Invalid("outbox shard"));
    }
    Ok(
        doc! {"shard_id": {"$in": buckets.iter().map(|bucket| i32::from(*bucket)).collect::<Vec<_>>()}},
    )
}

fn due_filter(now_ms: i64, terminated_members: &[String]) -> Document {
    let claim = if terminated_members.is_empty() {
        claim_available(Bson::Int64(now_ms))
    } else {
        let dead: Vec<&str> = terminated_members.iter().map(String::as_str).collect();
        doc! {"$or": [
            claim_available(Bson::Int64(now_ms)),
            {"$in": ["$claim.member", dead]},
        ]}
    };
    doc! {
        "status": PENDING.as_str(), "next_attempt_at_ms": {"$lte": now_ms},
        "hold": {"$exists": false}, "$expr": claim,
    }
}

fn claim_available(now: Bson) -> Document {
    doc! {"$or": [
        {"$not": [{"$in": [{"$type": "$claim.expires_at_ms"}, ["int", "long"]]}]},
        {"$lte": ["$claim.expires_at_ms", now]},
    ]}
}

fn exact_field(path: &str, value: Option<&Bson>) -> Document {
    value.map_or_else(
        || doc! {"$eq": [{"$type": path}, "missing"]},
        |stored| doc! {"$eq": [path, {"$literal": stored.clone()}]},
    )
}

const EFFECT_FIELDS: &[&str] = &[
    "debt_key",
    "kind",
    "sandbox_id",
    "owner_id",
    "shard_id",
    "resource_kind",
    "resource_id",
    "op_id",
    "op_fence",
    "payload",
    "guard_resolution",
    "prepared",
    "source_guard",
    "retirement_successor",
    "settlement",
    "attempts",
    custody::LINEAGE_FIELDS[0],
    custody::LINEAGE_FIELDS[1],
];

fn restrict_effect(filter: &mut Document, effect: &Document) {
    let expr = filter
        .get_document_mut("$expr")
        .expect("effect CAS uses an expression");
    let clauses = expr
        .get_array_mut("$and")
        .expect("effect CAS uses conjunctive predicates");
    clauses.extend(
        EFFECT_FIELDS
            .iter()
            .map(|field| Bson::Document(exact_field(&format!("${field}"), effect.get(field)))),
    );
}

impl OutboxDebtStore {
    async fn terminated_claim_holders(
        &self,
        buckets: &[u16],
        now_ms: i64,
    ) -> Result<Vec<String>, WriterError> {
        use mongodb::options::{ReadConcern, ReadPreference};

        let mut filter = bucket_filter(buckets)?;
        filter.extend(doc! {
            "status": PENDING.as_str(),
            "next_attempt_at_ms": {"$lte": now_ms},
            "hold": {"$exists": false},
            "claim.expires_at_ms": {"$gt": now_ms},
        });
        let holders = self.rows.distinct("claim.member", filter).await?;
        let members_in_claim: Vec<String> = holders
            .into_iter()
            .filter_map(|value| match value {
                Bson::String(member) if !member.is_empty() => Some(member),
                _ => None,
            })
            .collect();
        if members_in_claim.is_empty() {
            return Ok(Vec::new());
        }
        let members = self
            .rows
            .client()
            .database(&self.rows.namespace().db)
            .collection::<Document>(crate::store::agent_ownership::MEMBERS);
        let mut termination = crate::store::agent_ownership::terminated_incarnation_filter();
        termination.insert("_id", doc! {"$in": members_in_claim});
        let mut cursor = members
            .find(termination)
            .projection(doc! {"_id": 1})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await?;
        let mut dead = Vec::new();
        while let Some(row) = cursor.next().await.transpose()? {
            if let Ok(id) = row.get_str("_id") {
                dead.push(id.to_owned());
            }
        }
        Ok(dead)
    }

    async fn is_member_terminated(&self, member_id: &str) -> Result<bool, WriterError> {
        use mongodb::options::{ReadConcern, ReadPreference};

        let members = self
            .rows
            .client()
            .database(&self.rows.namespace().db)
            .collection::<Document>(crate::store::agent_ownership::MEMBERS);
        let mut termination = crate::store::agent_ownership::terminated_incarnation_filter();
        termination.insert("_id", member_id);
        let row = members
            .find_one(termination)
            .projection(doc! {"_id": 1})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await?;
        Ok(row.is_some())
    }

    pub(crate) async fn due_in(
        &self,
        buckets: &[u16],
        now_ms: i64,
        limit: u16,
    ) -> Result<Vec<DebtCandidate>, WriterError> {
        let mut filter = bucket_filter(buckets)?;
        if limit > 32 {
            return Err(WriterError::Invalid("outbox page size"));
        }
        if limit == 0 || buckets.is_empty() {
            return Ok(Vec::new());
        }
        let dead = self
            .terminated_claim_holders(buckets, now_ms)
            .await
            .unwrap_or_default();
        filter.extend(due_filter(now_ms, &dead));
        let mut cursor = self
            .rows
            .find(filter)
            .sort(doc! {"next_attempt_at_ms": 1, "_id": 1})
            .limit(i64::from(limit))
            .await?;
        let mut candidates = Vec::new();
        while let Some(row) = cursor.next().await.transpose()? {
            let mut due = self.checked_candidate(&row).await?;
            if counters_exhausted(due.attempts, due.claim_revision) {
                due.payload = DebtPayload::Invalid(AttemptError::CounterExhausted);
            }
            candidates.push(due);
        }
        Ok(candidates)
    }

    async fn checked_candidate(&self, row: &Document) -> Result<DebtCandidate, WriterError> {
        let mut result = candidate(row)?;
        if !matches!(result.payload, DebtPayload::Invalid(_)) {
            if let Some(key) = source_guard(row)? {
                let source = self.rows.find_one(doc! {"_id": key}).await?;
                if source
                    .as_ref()
                    .is_none_or(|source| !linked_guard_matches(source, row).unwrap_or(false))
                {
                    result.payload = DebtPayload::Invalid(AttemptError::InvalidPayload);
                }
            }
            if custody::unlinked_supplement(&self.rows, row, &result).await? {
                result.payload = DebtPayload::Invalid(AttemptError::InvalidPayload);
            }
        }
        Ok(result)
    }

    pub(crate) async fn claim_in(
        &self,
        candidate: &DebtCandidate,
        member: &str,
        now_ms: i64,
        expires_at_ms: i64,
    ) -> Result<ClaimOutcome, WriterError> {
        nonempty(member)?;
        if expires_at_ms <= now_ms || candidate.next_attempt_at_ms > now_ms {
            return Err(WriterError::Invalid("claim lease"));
        }
        let prev_member = candidate
            .stored_claim
            .as_ref()
            .and_then(Bson::as_document)
            .and_then(|claim| claim.get_str("member").ok())
            .filter(|holder| !holder.is_empty() && *holder != member);
        let prev_terminated = match prev_member {
            Some(prev) => self.is_member_terminated(prev).await?,
            None => false,
        };
        let claim_clause = if let Some(prev) = prev_member.filter(|_| prev_terminated) {
            doc! {"$or": [
                claim_available(Bson::Document(doc! {"$toLong": "$$NOW"})),
                {"$eq": ["$claim.member", {"$literal": prev}]},
            ]}
        } else {
            claim_available(Bson::Document(doc! {"$toLong": "$$NOW"}))
        };
        let mut filter = doc! {
            "_id": &candidate.debt_key, "sandbox_id": &candidate.sandbox_id,
            "owner_id": candidate.owner_id.as_str(),
            "shard_id": i32::from(candidate.shard_id), "status": PENDING.as_str(),
            "kind": candidate.kind.as_str(), "attempts": signed(candidate.attempts)?,
            "next_attempt_at_ms": candidate.next_attempt_at_ms, "hold": {"$exists": false},
            "$expr": {"$and": [
                {"$gt": [expires_at_ms, {"$toLong": "$$NOW"}]},
                {"$lte": ["$next_attempt_at_ms", {"$toLong": "$$NOW"}]},
                claim_clause,
                exact_field("$op_fence", candidate.stored_origin_fence.as_ref()),
                exact_field("$claim", candidate.stored_claim.as_ref()),
                exact_field("$claim_revision", candidate.stored_claim_revision.as_ref()),
            ]},
        };
        restrict_effect(&mut filter, &candidate.stored_effect);
        if counters_exhausted(candidate.attempts, candidate.claim_revision) {
            let changed = self.rows.update_one(filter, doc! {
                "$set": {"status": OutboxStatus::DeadLetter.as_str(), "last_error": AttemptError::CounterExhausted.as_str()},
                "$unset": {"claim": ""},
            }).await?;
            return Ok(if changed.matched_count == 1 {
                ClaimOutcome::Isolated(AttemptError::CounterExhausted)
            } else {
                ClaimOutcome::Superseded
            });
        }
        let next = signed(candidate.claim_revision.unwrap_or(0))?
            .checked_add(1)
            .ok_or(WriterError::Invalid("claim revision exhausted"))?;
        let row = self
            .rows
            .find_one_and_update(
                filter,
                doc! {"$set": {
                    "claim_revision": next,
                    "claim": {
                        "member": member, "expires_at_ms": expires_at_ms,
                        "invalid_metadata": matches!(candidate.payload, DebtPayload::Invalid(AttemptError::InvalidEnvelope)),
                    },
                }},
            )
            .return_document(ReturnDocument::After)
            .await?;
        match row {
            Some(row) => {
                let mut current = self.checked_candidate(&row).await?;
                let acquired = current
                    .stored_claim
                    .ok_or(WriterError::Invalid("missing acquired claim"))?;
                current.stored_effect.insert("claim", acquired);
                Ok(ClaimOutcome::Claimed(ClaimToken {
                    debt_key: current.debt_key,
                    member: member.to_owned(),
                    revision: next as u64,
                    expires_at_ms,
                    settlement_blocked: matches!(
                        current.payload,
                        DebtPayload::MigratedCredential {
                            unobserved: true,
                            ..
                        }
                    ),
                    home: match &current.payload {
                        DebtPayload::HomeReservation(reservation) => {
                            Some(Box::new(ClaimedHome::Reservation(reservation.clone())))
                        }
                        DebtPayload::HomeGroup(homes) => {
                            Some(Box::new(ClaimedHome::Group(homes.clone())))
                        }
                        _ => None,
                    },
                    stored_effect: current.stored_effect,
                    invalid: match (&candidate.payload, &current.payload) {
                        (DebtPayload::Invalid(error), _) | (_, DebtPayload::Invalid(error)) => {
                            Some(*error)
                        }
                        _ => None,
                    },
                }))
            }
            None => Ok(ClaimOutcome::Superseded),
        }
    }

    pub(crate) async fn finish_claim(
        &self,
        claim: &ClaimToken,
        outcome: AttemptResult,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        self.finish_claim_in_session(None, claim, outcome, now_ms)
            .await
    }

    pub(super) async fn finish_claim_in_session(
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
                if !matches!(claim.home.as_deref(), Some(ClaimedHome::Group(targets)) if valid_home_group_finality(&claim.debt_key, targets, &finality))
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
                super::late_mint_watch::settled_with_watch_fields(&evidence_id, None, now_ms)?,
            ),
            AttemptResult::SettledWithLateMintWatch { evidence_id, watch } => (
                SETTLED,
                super::late_mint_watch::settled_with_watch_fields(
                    &evidence_id,
                    Some(&watch),
                    now_ms,
                )?,
            ),
            // The eligible due time stays; a successor re-reads and qualifies.
            AttemptResult::Readmit { admission } => {
                let admission = super::reauthorization::encode_admission(&admission)?;
                let mut fields =
                    doc! {"last_error": AttemptError::ReauthorizationRequired.as_str()};
                fields.insert(super::reauthorization::ADMISSION, admission);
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

    pub(crate) async fn unsettled_inventory(
        &self,
        buckets: &[u16],
    ) -> Result<Vec<OutboxInventory>, WriterError> {
        self.inventory_for_statuses(buckets, &["pending", "guard_pending", "dead_letter"])
            .await
    }

    async fn inventory_for_statuses(
        &self,
        buckets: &[u16],
        statuses: &[&str],
    ) -> Result<Vec<OutboxInventory>, WriterError> {
        let mut scope = bucket_filter(buckets)?;
        scope.insert("status", doc! {"$in": statuses});
        let mut cursor = self
            .rows
            .aggregate([
                doc! {"$match": scope},
                doc! {"$group": {
                    "_id": {"kind": "$kind", "status": "$status"},
                    "count": {"$sum": 1_i64}, "oldest_created_at_ms": {"$min": "$created_at_ms"},
                }},
            ])
            .await?;
        let mut inventory = Vec::new();
        while let Some(row) = cursor.next().await.transpose()? {
            let labels = row
                .get_document("_id")
                .map_err(|_| WriterError::Invalid("inventory labels"))?;
            inventory.push(OutboxInventory {
                kind: kind(labels)?,
                status: status(labels)?,
                count: u64::try_from(integer(&row, "count")?)
                    .map_err(|_| WriterError::Invalid("inventory count"))?,
                oldest_created_at_ms: integer(&row, "oldest_created_at_ms")?,
            });
        }
        Ok(inventory)
    }
}

/// Validate a migrated credential debt before a store caller counts it as evidence.
pub(in crate::store) fn decode_migrated_credential(
    row: &Document,
) -> Result<DebtPayload, WriterError> {
    let payload = decode_payload(row, CREDENTIAL, None)?;
    verify_stored_identity(row)?;
    if status(row)? == PENDING {
        let claim = ClaimMetadata::read(row);
        if !claim.valid {
            return Err(WriterError::Invalid("stored debt claim metadata"));
        }
        if counters_exhausted(stored_attempts(row)?, claim.revision) {
            return Err(WriterError::Invalid("stored debt counters exhausted"));
        }
    }
    Ok(payload)
}

pub(super) fn kind(row: &Document) -> Result<CompensationDebtKind, WriterError> {
    match string(row, "kind")? {
        "credential_revoke" => Ok(CREDENTIAL),
        "channel_unbind" => Ok(CompensationDebtKind::ChannelUnbind),
        "home_storage_release" => Ok(CompensationDebtKind::HomeStorageRelease),
        "pool_claim_cleanup" => Ok(CompensationDebtKind::PoolClaimCleanup),
        _ => Err(WriterError::Invalid("stored debt kind")),
    }
}
