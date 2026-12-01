use super::*;

use futures_util::StreamExt as _;

use super::row_state::{
    decode_payload, linked_guard_matches, source_guard, validate_reservation_finality,
};
use super::settlement::{fence, verify_stored_identity};
use layer2_core::SHARD_BUCKET_COUNT;
use mongodb::options::ReturnDocument;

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

fn due_filter(now_ms: i64) -> Document {
    doc! {
        "status": PENDING.as_str(), "next_attempt_at_ms": {"$lte": now_ms},
        "$expr": claim_available(Bson::Int64(now_ms)),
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

pub(super) fn valid_home_group_finality(
    targets: &[HomeReleaseTarget],
    evidence: &[HomeReleaseFinality],
) -> bool {
    !targets.is_empty()
        && targets.len() == evidence.len()
        && targets.iter().zip(evidence).all(|(target, proof)| {
            target == &proof.target
                && nonempty(&proof.evidence_id).is_ok()
                && proof.evidence_id.len() <= 256
                && match (target, &proof.observed) {
                    (HomeReleaseTarget::Confirmed(_), None) => true,
                    (HomeReleaseTarget::Reservation(original), Some(observed)) => {
                        validate_reservation_finality(
                            original,
                            &HomeReservationFinality {
                                evidence_id: proof.evidence_id.clone(),
                                observed: observed.clone(),
                            },
                        )
                        .is_ok()
                    }
                    _ => false,
                }
        })
}

impl OutboxDebtStore {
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
        filter.extend(due_filter(now_ms));
        let mut cursor = self
            .rows
            .find(filter)
            .sort(doc! {"next_attempt_at_ms": 1, "_id": 1})
            .limit(i64::from(limit))
            .await?;
        let mut candidates = Vec::new();
        while let Some(row) = cursor.next().await.transpose()? {
            let mut due = self.checked_candidate(&row).await?;
            if exhausted(&due) {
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
        let mut filter = doc! {
            "_id": &candidate.debt_key, "sandbox_id": &candidate.sandbox_id,
            "owner_id": candidate.owner_id.as_str(),
            "shard_id": i32::from(candidate.shard_id), "status": PENDING.as_str(),
            "kind": candidate.kind.as_str(), "attempts": signed(candidate.attempts)?,
            "next_attempt_at_ms": candidate.next_attempt_at_ms,
            "$expr": {"$and": [
                {"$gt": [expires_at_ms, {"$toLong": "$$NOW"}]},
                {"$lte": ["$next_attempt_at_ms", {"$toLong": "$$NOW"}]},
                claim_available(Bson::Document(doc! {"$toLong": "$$NOW"})),
                exact_field("$op_fence", candidate.stored_origin_fence.as_ref()),
                exact_field("$claim", candidate.stored_claim.as_ref()),
                exact_field("$claim_revision", candidate.stored_claim_revision.as_ref()),
            ]},
        };
        restrict_effect(&mut filter, &candidate.stored_effect);
        if exhausted(candidate) {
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
            let Some(row) = self.rows.find_one(filter.clone()).await? else {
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
            AttemptResult::Settled { .. } if claim.settlement_blocked || claim.home.is_some() => {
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
            AttemptResult::Settled { evidence_id } => {
                nonempty(&evidence_id)?;
                if evidence_id.len() > 256 {
                    return Err(WriterError::Invalid("settlement evidence id"));
                }
                (
                    SETTLED,
                    doc! {"settlement": {"at_ms": now_ms, "evidence_id": evidence_id}},
                )
            }
            AttemptResult::Retry { .. }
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
        let changed = self
            .rows
            .update_one(
                filter,
                doc! {
                    "$set": set, "$unset": unset, "$inc": {"attempts": i64::from(attempts < i64::MAX)},
                },
            )
            .await?;
        Ok(if changed.matched_count == 1 {
            WriteDisposition::Applied(result)
        } else {
            WriteDisposition::Superseded
        })
    }

    pub(crate) async fn inventory(
        &self,
        buckets: &[u16],
    ) -> Result<Vec<OutboxInventory>, WriterError> {
        let mut scope = bucket_filter(buckets)?;
        scope.insert(
            "status",
            doc! {"$in": ["pending", "guard_pending", "settled", "dead_letter"]},
        );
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

fn candidate(row: &Document) -> Result<DebtCandidate, WriterError> {
    let kind = kind(row)?;
    let stored_claim = row.get("claim").cloned();
    let stored_claim_revision = row.get("claim_revision").cloned();
    let claim_revision = integer(row, "claim_revision")
        .ok()
        .filter(|revision| *revision > 0)
        .map(|revision| revision as u64);
    let claim_valid = match &stored_claim {
        None => stored_claim_revision.is_none() || claim_revision.is_some(),
        Some(Bson::Document(claim)) => {
            claim_revision.is_some()
                && string(claim, "member").is_ok()
                && integer(claim, "expires_at_ms").is_ok()
                && matches!(
                    claim.get("invalid_metadata"),
                    None | Some(Bson::Boolean(false))
                )
        }
        _ => false,
    };
    let identity = verify_stored_identity(row).and_then(|()| super::settlement::native_origin(row));
    let (payload, origin) = match identity {
        Ok(origin) if claim_valid => (
            decode_payload(row, kind, origin.as_ref())
                .unwrap_or(DebtPayload::Invalid(AttemptError::InvalidPayload)),
            origin,
        ),
        _ => (DebtPayload::Invalid(AttemptError::InvalidEnvelope), None),
    };
    Ok(DebtCandidate {
        debt_key: row
            .get_str("_id")
            .map_err(|_| WriterError::Invalid("stored debt key"))?
            .to_owned(),
        sandbox_id: row
            .get_str("sandbox_id")
            .map_err(|_| WriterError::Invalid("stored Sandbox id"))?
            .to_owned(),
        kind,
        owner_id: SubjectId::new(
            row.get_str("owner_id")
                .map_err(|_| WriterError::Invalid("stored owner id"))?,
        ),
        origin,
        payload,
        origin_fence: fence(row).ok(),
        stored_origin_fence: row.get("op_fence").cloned(),
        stored_claim,
        stored_claim_revision,
        stored_effect: EFFECT_FIELDS
            .iter()
            .filter_map(|field| {
                row.get(field)
                    .map(|value| (field.to_string(), value.clone()))
            })
            .collect(),
        shard_id: u16::try_from(integer(row, "shard_id")?)
            .map_err(|_| WriterError::Invalid("stored shard"))?,
        attempts: u64::try_from(integer(row, "attempts")?)
            .map_err(|_| WriterError::Invalid("stored attempts"))?,
        claim_revision,
        next_attempt_at_ms: integer(row, "next_attempt_at_ms")?,
    })
}

fn exhausted(candidate: &DebtCandidate) -> bool {
    candidate.attempts == i64::MAX as u64 || candidate.claim_revision == Some(i64::MAX as u64)
}

pub(super) fn kind(row: &Document) -> Result<CompensationDebtKind, WriterError> {
    match string(row, "kind")? {
        "credential_revoke" => Ok(CREDENTIAL),
        "channel_unbind" => Ok(CompensationDebtKind::ChannelUnbind),
        "home_storage_release" => Ok(CompensationDebtKind::HomeStorageRelease),
        _ => Err(WriterError::Invalid("stored debt kind")),
    }
}
