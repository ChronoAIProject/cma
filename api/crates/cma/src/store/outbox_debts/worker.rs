use super::*;

use futures_util::StreamExt as _;

use super::settlement::{fence, kind as row_kind, verify_stored_identity};
use layer2_core::SHARD_BUCKET_COUNT;
use mongodb::options::ReturnDocument;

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
            candidates.push(candidate(&row)?);
        }
        Ok(candidates)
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
        let filter = doc! {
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
                let current = self::candidate(&row)?;
                Ok(ClaimOutcome::Claimed(ClaimToken {
                    debt_key: current.debt_key,
                    member: member.to_owned(),
                    revision: next as u64,
                    expires_at_ms,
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
        let filter = doc! {
            "_id": &claim.debt_key, "status": PENDING.as_str(),
            "claim.member": &claim.member, "claim_revision": signed(claim.revision)?,
            "claim.expires_at_ms": claim.expires_at_ms,
            "$expr": {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
            "attempts": {"$lt": i64::MAX},
        };
        let (result, fields) = match outcome {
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
                    "$set": set, "$unset": unset, "$inc": {"attempts": 1_i64},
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
                kind: kind_value(
                    labels
                        .get_str("kind")
                        .map_err(|_| WriterError::Invalid("inventory kind"))?,
                )?,
                status: status_value(
                    labels
                        .get_str("status")
                        .map_err(|_| WriterError::Invalid("inventory status"))?,
                )?,
                count: u64::try_from(integer(&row, "count")?)
                    .map_err(|_| WriterError::Invalid("inventory count"))?,
                oldest_created_at_ms: integer(&row, "oldest_created_at_ms")?,
            });
        }
        Ok(inventory)
    }
}

fn candidate(row: &Document) -> Result<DebtCandidate, WriterError> {
    let kind = row_kind(row)?;
    let stored_claim = row.get("claim").cloned();
    let stored_claim_revision = row.get("claim_revision").cloned();
    let claim_revision = integer(row, "claim_revision")
        .ok()
        .filter(|revision| (1..i64::MAX).contains(revision))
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
        shard_id: u16::try_from(integer(row, "shard_id")?)
            .map_err(|_| WriterError::Invalid("stored shard"))?,
        attempts: u64::try_from(integer(row, "attempts")?)
            .map_err(|_| WriterError::Invalid("stored attempts"))?,
        claim_revision,
        next_attempt_at_ms: integer(row, "next_attempt_at_ms")?,
    })
}

fn targets<T: serde::de::DeserializeOwned>(payload: &Document) -> Result<Vec<T>, WriterError> {
    mongodb::bson::deserialize_from_bson(
        payload
            .get("targets")
            .cloned()
            .ok_or(WriterError::Invalid("debt targets"))?,
    )
    .map_err(|_| WriterError::Invalid("debt targets"))
}

pub(super) fn decode_payload(
    row: &Document,
    kind: CompensationDebtKind,
    origin: Option<&Origin>,
) -> Result<DebtPayload, WriterError> {
    let payload = row
        .get_document("payload")
        .map_err(|_| WriterError::Invalid("debt payload"))?;
    if let Some(origin) = origin {
        return match kind {
            CREDENTIAL if payload.contains_key("mint_op_id") => {
                let mint = string(payload, "mint_op_id")?;
                if mint != origin.key_tree().credential_issuance_key().as_str() {
                    return Err(WriterError::Invalid("guard mint identity"));
                }
                let prepared = super::settlement::prepared(row)?
                    .ok_or(WriterError::Invalid("payable mint reservation"))?;
                Ok(DebtPayload::Credentials(vec![prepared.target(mint)]))
            }
            CREDENTIAL => Ok(DebtPayload::Credentials(targets(payload)?)),
            CompensationDebtKind::ChannelUnbind => Ok(DebtPayload::Channels(targets(payload)?)),
            CompensationDebtKind::HomeStorageRelease => {
                Ok(DebtPayload::Home(Box::new(decode(payload)?)))
            }
        };
    }
    match kind {
        CREDENTIAL => {
            let mint_fields = ["mint_op_id", "provider_identity", "request_digest"];
            let mint = if mint_fields.iter().any(|field| payload.contains_key(field)) {
                let prepared = PreparedMintIdentity {
                    provider_identity: string(payload, "provider_identity")?.to_owned(),
                    request_digest: string(payload, "request_digest")?.to_owned(),
                };
                prepared.validate()?;
                Some(prepared.target(string(payload, "mint_op_id")?))
            } else {
                None
            };
            let key_ids = match payload.get("legacy_provider_key_ids") {
                None => Vec::new(),
                Some(Bson::Array(keys)) => keys
                    .iter()
                    .map(|key| {
                        let key = key
                            .as_str()
                            .ok_or(WriterError::Invalid("historical key id"))?;
                        nonempty(key)?;
                        Ok(key.to_owned())
                    })
                    .collect::<Result<Vec<_>, WriterError>>()?,
                _ => return Err(WriterError::Invalid("historical key ids")),
            };
            let unobserved = match payload.get("legacy_unobserved") {
                None => false,
                Some(Bson::Boolean(value)) => *value,
                _ => return Err(WriterError::Invalid("historical issuance evidence")),
            };
            if mint.is_none() && key_ids.is_empty() && !unobserved {
                return Err(WriterError::Invalid("historical credential evidence"));
            }
            Ok(DebtPayload::MigratedCredential {
                mint,
                key_ids,
                unobserved,
            })
        }
        CompensationDebtKind::HomeStorageRelease => Ok(DebtPayload::MigratedHome(payload.clone())),
        CompensationDebtKind::ChannelUnbind => Err(WriterError::Invalid("historical channel debt")),
    }
}

fn kind_value(value: &str) -> Result<CompensationDebtKind, WriterError> {
    match value {
        "credential_revoke" => Ok(CompensationDebtKind::CredentialRevoke),
        "channel_unbind" => Ok(CompensationDebtKind::ChannelUnbind),
        "home_storage_release" => Ok(CompensationDebtKind::HomeStorageRelease),
        _ => Err(WriterError::Invalid("inventory kind")),
    }
}

fn status_value(value: &str) -> Result<OutboxStatus, WriterError> {
    match value {
        "guard_pending" => Ok(OutboxStatus::GuardPending),
        "pending" => Ok(OutboxStatus::Pending),
        "settled" => Ok(OutboxStatus::Settled),
        "dead_letter" => Ok(OutboxStatus::DeadLetter),
        _ => Err(WriterError::Invalid("inventory status")),
    }
}

fn normalized_targets<T: Clone + Eq, K: Ord>(
    targets: &[T],
    identity: impl Fn(&T) -> Result<K, WriterError>,
) -> Result<Vec<T>, WriterError> {
    let mut unique = std::collections::BTreeMap::new();
    for target in targets {
        let identity = identity(target)?;
        if unique
            .insert(identity, target.clone())
            .is_some_and(|old| old != *target)
        {
            return Err(WriterError::Invalid("conflicting targets"));
        }
    }
    if unique.is_empty() {
        return Err(WriterError::Invalid("empty payable obligation"));
    }
    Ok(unique.into_values().collect())
}

impl PendingIntent {
    pub(super) fn immutable_payload(
        &self,
        origin: &Origin,
    ) -> Result<(CompensationDebtKind, Document), WriterError> {
        use CompensationDebtKind::{ChannelUnbind, HomeStorageRelease};
        let serialize = |value| {
            mongodb::bson::serialize_to_bson(value).map_err(|_| WriterError::Invalid("target BSON"))
        };
        Ok(match self {
            Self::CredentialRevoke(targets) => {
                let targets = normalized_targets(targets, |target| {
                    Ok(match target {
                        CredentialTarget::Mint {
                            mint_op_id,
                            provider_identity,
                            request_digest,
                        } => {
                            nonempty(mint_op_id)?;
                            PreparedMintIdentity {
                                provider_identity: provider_identity.clone(),
                                request_digest: request_digest.clone(),
                            }
                            .validate()?;
                            (0, mint_op_id.clone(), String::new())
                        }
                        CredentialTarget::Key {
                            provider_identity,
                            provider_key_id,
                        } => {
                            nonempty(provider_identity)?;
                            nonempty(provider_key_id)?;
                            (1, provider_identity.clone(), provider_key_id.clone())
                        }
                    })
                })?;
                (CREDENTIAL, doc! {"targets": serialize(&targets)?})
            }
            Self::ChannelUnbind(targets) => {
                let targets = normalized_targets(targets, |target| {
                    for value in [
                        &target.channel_id,
                        &target.connection_ref,
                        &target.binding_id,
                    ] {
                        nonempty(value)?;
                    }
                    if target.version == 0 {
                        return Err(WriterError::Invalid("binding version"));
                    }
                    signed(target.version)?;
                    Ok((
                        target.channel_id.clone(),
                        target.connection_ref.clone(),
                        target.binding_id.clone(),
                    ))
                })?;
                let targets = mongodb::bson::serialize_to_bson(&targets)
                    .map_err(|_| WriterError::Invalid("target BSON"))?;
                (ChannelUnbind, doc! {"targets": targets})
            }
            Self::HomeStorageRelease(target) => {
                nonempty(&target.allocation_id)?;
                nonempty(&target.allocation_uid)?;
                let valid = target.home.sandbox_id == origin.sandbox_id.as_str()
                    && target.home.validate().is_ok()
                    && target
                        .receipt
                        .as_ref()
                        .is_none_or(|receipt| receipt.validate_for(&target.home).is_ok());
                if !valid {
                    return Err(WriterError::Invalid("original home authority"));
                }
                (HomeStorageRelease, encode(target.as_ref())?)
            }
        })
    }
}
