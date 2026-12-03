//! Durable post-settlement late-key watch persisted atomically on settled
//! DirectRevocation Mint debt rows (zero extra collections, zero E1 migration).

use futures_util::StreamExt as _;
use layer2_core::SHARD_BUCKET_COUNT;
use mongodb::options::ReturnDocument;

use super::*;

pub(crate) const LATE_MINT_WATCH_FIELD: &str = "late_mint_watch";
/// First patrol delay after an unsettled DirectRevocation Mint settles empty
/// post-quiescence (~35s total from dispatch/activation).
pub(crate) const LATE_MINT_WATCH_INITIAL_DELAY_MS: i64 = 15_000;
/// Bounded post-settlement patrol horizon (24h). After this horizon, an empty
/// confirming read started at or after `expires_at_ms` marks the watch exhausted.
pub(crate) const LATE_MINT_WATCH_HORIZON_MS: i64 = 24 * 60 * 60 * 1_000;
/// Atomic claim lease duration for crash/restart recovery across replicas.
pub(crate) const LATE_MINT_WATCH_LEASE_MS: i64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LateMintWatchTarget {
    pub mint_op_id: String,
    pub provider_identity: String,
    pub request_digest: String,
}

impl LateMintWatchTarget {
    pub(super) fn validate(&self) -> Result<(), WriterError> {
        nonempty(&self.mint_op_id)?;
        PreparedMintIdentity {
            provider_identity: self.provider_identity.clone(),
            request_digest: self.request_digest.clone(),
        }
        .validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LateMintWatchHandoff {
    pub targets: Vec<LateMintWatchTarget>,
    pub initial_delay_ms: i64,
    pub horizon_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LateMintWatchCandidate {
    pub debt_key: String,
    pub sandbox_id: String,
    pub owner_id: SubjectId,
    pub shard_id: u16,
    pub targets: Vec<LateMintWatchTarget>,
    pub next_patrol_at_ms: i64,
    pub expires_at_ms: i64,
    pub attempts: u64,
    pub claim_revision: Option<u64>,
    stored_claim: Option<Bson>,
    stored_claim_revision: Option<Bson>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LateMintWatchClaim {
    pub debt_key: String,
    pub member: String,
    pub revision: u64,
    pub lease_until_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LateMintWatchOutcome {
    Revoked {
        revoked_keys: Vec<String>,
    },
    Reschedule {
        next_patrol_at_ms: i64,
        last_error: Option<AttemptError>,
    },
    Exhausted,
}

pub(super) fn settled_with_watch_fields(
    evidence_id: &str,
    watch: Option<&LateMintWatchHandoff>,
    now_ms: i64,
) -> Result<Document, WriterError> {
    nonempty(evidence_id)?;
    if evidence_id.len() > 256 {
        return Err(WriterError::Invalid("settlement evidence id"));
    }
    let mut fields = doc! {"settlement": {"at_ms": now_ms, "evidence_id": evidence_id}};
    if let Some(handoff) = watch {
        fields.insert(
            LATE_MINT_WATCH_FIELD,
            encode_initial_watch(handoff, now_ms)?,
        );
    }
    Ok(fields)
}

pub(super) fn encode_initial_watch(
    handoff: &LateMintWatchHandoff,
    settled_at_ms: i64,
) -> Result<Document, WriterError> {
    if handoff.targets.is_empty()
        || handoff.initial_delay_ms <= 0
        || handoff.horizon_ms < handoff.initial_delay_ms
    {
        return Err(WriterError::Invalid("late mint watch handoff"));
    }
    for target in &handoff.targets {
        target.validate()?;
    }
    let targets = mongodb::bson::serialize_to_bson(&handoff.targets)
        .map_err(|_| WriterError::Invalid("late mint watch targets"))?;
    Ok(doc! {
        "status": "active",
        "targets": targets,
        "created_at_ms": settled_at_ms,
        "next_patrol_at_ms": settled_at_ms.saturating_add(handoff.initial_delay_ms),
        "expires_at_ms": settled_at_ms.saturating_add(handoff.horizon_ms),
        "attempts": 0_i64,
    })
}

fn watch_claim_available(now: Bson) -> Document {
    doc! {"$or": [
        {"$not": [{"$in": [{"$type": "$late_mint_watch.claim.lease_until_ms"}, ["int", "long"]]}]},
        {"$lte": ["$late_mint_watch.claim.lease_until_ms", now]},
    ]}
}

fn exact_watch_field(path: &str, value: Option<&Bson>) -> Document {
    value.map_or_else(
        || doc! {"$eq": [{"$type": path}, "missing"]},
        |stored| doc! {"$eq": [path, {"$literal": stored.clone()}]},
    )
}

fn decode_watch_candidate(row: &Document) -> Result<LateMintWatchCandidate, WriterError> {
    let watch = row
        .get_document(LATE_MINT_WATCH_FIELD)
        .map_err(|_| WriterError::Invalid("late mint watch document"))?;
    if string(watch, "status")? != "active" {
        return Err(WriterError::Invalid("late mint watch status"));
    }
    let targets: Vec<LateMintWatchTarget> = mongodb::bson::deserialize_from_bson(
        watch
            .get("targets")
            .cloned()
            .ok_or(WriterError::Invalid("late mint watch targets"))?,
    )
    .map_err(|_| WriterError::Invalid("late mint watch targets"))?;
    if targets.is_empty() {
        return Err(WriterError::Invalid("late mint watch targets"));
    }
    for target in &targets {
        target.validate()?;
    }
    let attempts = u64::try_from(integer(watch, "attempts")?)
        .map_err(|_| WriterError::Invalid("late mint watch attempts"))?;
    let claim_revision = optional_integer(watch, "claim_revision")?
        .map(|rev| u64::try_from(rev).map_err(|_| WriterError::Invalid("watch claim revision")))
        .transpose()?;
    Ok(LateMintWatchCandidate {
        debt_key: string(row, "_id")?.to_owned(),
        sandbox_id: string(row, "sandbox_id")?.to_owned(),
        owner_id: SubjectId::new(string(row, "owner_id")?),
        shard_id: u16::try_from(integer(row, "shard_id")?)
            .map_err(|_| WriterError::Invalid("stored shard"))?,
        targets,
        next_patrol_at_ms: integer(watch, "next_patrol_at_ms")?,
        expires_at_ms: integer(watch, "expires_at_ms")?,
        attempts,
        claim_revision,
        stored_claim: watch.get("claim").cloned(),
        stored_claim_revision: watch.get("claim_revision").cloned(),
    })
}

impl OutboxDebtStore {
    pub(crate) async fn due_late_mint_watches_in(
        &self,
        buckets: &[u16],
        now_ms: i64,
        limit: u16,
    ) -> Result<Vec<LateMintWatchCandidate>, WriterError> {
        if buckets.iter().any(|bucket| *bucket >= SHARD_BUCKET_COUNT) {
            return Err(WriterError::Invalid("outbox shard"));
        }
        if limit > 32 {
            return Err(WriterError::Invalid("outbox page size"));
        }
        if limit == 0 || buckets.is_empty() {
            return Ok(Vec::new());
        }
        let filter = doc! {
            "status": SETTLED.as_str(),
            "shard_id": {"$in": buckets.iter().map(|bucket| i32::from(*bucket)).collect::<Vec<_>>()},
            "late_mint_watch.status": "active",
            "late_mint_watch.next_patrol_at_ms": {"$lte": now_ms},
            "$expr": watch_claim_available(Bson::Int64(now_ms)),
        };
        let mut cursor = self
            .rows
            .find(filter)
            .sort(doc! {"late_mint_watch.next_patrol_at_ms": 1, "_id": 1})
            .limit(i64::from(limit))
            .await?;
        let mut watches = Vec::new();
        while let Some(row) = cursor.next().await.transpose()? {
            match decode_watch_candidate(&row) {
                Ok(watch) => watches.push(watch),
                Err(_) => tracing::warn!(
                    debt_key = row.get_str("_id").unwrap_or("unknown"),
                    "Skipping malformed late_mint_watch subdocument during patrol scan"
                ),
            }
        }
        Ok(watches)
    }

    pub(crate) async fn claim_late_mint_watch(
        &self,
        watch: &LateMintWatchCandidate,
        member: &str,
        now_ms: i64,
        lease_until_ms: i64,
    ) -> Result<Option<LateMintWatchClaim>, WriterError> {
        nonempty(member)?;
        if lease_until_ms <= now_ms || watch.next_patrol_at_ms > now_ms {
            return Err(WriterError::Invalid("watch claim lease"));
        }
        let next = signed(watch.claim_revision.unwrap_or(0))?
            .checked_add(1)
            .ok_or(WriterError::Invalid("watch claim revision exhausted"))?;
        let filter = doc! {
            "_id": &watch.debt_key,
            "sandbox_id": &watch.sandbox_id,
            "owner_id": watch.owner_id.as_str(),
            "shard_id": i32::from(watch.shard_id),
            "status": SETTLED.as_str(),
            "late_mint_watch.status": "active",
            "late_mint_watch.attempts": signed(watch.attempts)?,
            "late_mint_watch.next_patrol_at_ms": watch.next_patrol_at_ms,
            "$expr": {"$and": [
                {"$gt": [lease_until_ms, {"$toLong": "$$NOW"}]},
                {"$lte": ["$late_mint_watch.next_patrol_at_ms", {"$toLong": "$$NOW"}]},
                watch_claim_available(Bson::Document(doc! {"$toLong": "$$NOW"})),
                exact_watch_field("$late_mint_watch.claim", watch.stored_claim.as_ref()),
                exact_watch_field("$late_mint_watch.claim_revision", watch.stored_claim_revision.as_ref()),
            ]},
        };
        let updated = self
            .rows
            .find_one_and_update(
                filter,
                doc! {"$set": {
                    "late_mint_watch.claim_revision": next,
                    "late_mint_watch.claim": {
                        "member": member,
                        "lease_until_ms": lease_until_ms,
                    },
                }},
            )
            .return_document(ReturnDocument::After)
            .await?;
        Ok(updated.map(|_| LateMintWatchClaim {
            debt_key: watch.debt_key.clone(),
            member: member.to_owned(),
            revision: next as u64,
            lease_until_ms,
        }))
    }

    pub(crate) async fn finish_late_mint_watch(
        &self,
        claim: &LateMintWatchClaim,
        outcome: LateMintWatchOutcome,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        if claim.lease_until_ms <= now_ms {
            return Ok(WriteDisposition::Superseded);
        }
        let filter = doc! {
            "_id": &claim.debt_key,
            "status": SETTLED.as_str(),
            "late_mint_watch.status": "active",
            "late_mint_watch.claim_revision": signed(claim.revision)?,
            "late_mint_watch.claim.member": &claim.member,
            "late_mint_watch.claim.lease_until_ms": claim.lease_until_ms,
            "$expr": {"$gt": ["$late_mint_watch.claim.lease_until_ms", {"$toLong": "$$NOW"}]},
        };
        let mut set = Document::new();
        let mut unset = doc! {"late_mint_watch.claim": ""};
        let applied_status = match outcome {
            LateMintWatchOutcome::Revoked { revoked_keys } => {
                set.insert("late_mint_watch.status", "revoked");
                set.insert("late_mint_watch.revoked_at_ms", now_ms);
                set.insert("late_mint_watch.revoked_keys", revoked_keys);
                unset.insert("late_mint_watch.last_error", "");
                SETTLED
            }
            LateMintWatchOutcome::Reschedule {
                next_patrol_at_ms,
                last_error,
            } => {
                if next_patrol_at_ms <= now_ms {
                    return Err(WriterError::Invalid("watch retry due time"));
                }
                set.insert("late_mint_watch.next_patrol_at_ms", next_patrol_at_ms);
                match last_error {
                    Some(error) => {
                        set.insert("late_mint_watch.last_error", error.as_str());
                    }
                    None => {
                        unset.insert("late_mint_watch.last_error", "");
                    }
                }
                PENDING
            }
            LateMintWatchOutcome::Exhausted => {
                set.insert("late_mint_watch.status", "exhausted");
                set.insert("late_mint_watch.exhausted_at_ms", now_ms);
                unset.insert("late_mint_watch.last_error", "");
                SETTLED
            }
        };
        let changed = self
            .rows
            .update_one(
                filter,
                doc! {
                    "$set": set,
                    "$unset": unset,
                    "$inc": {"late_mint_watch.attempts": 1_i64},
                },
            )
            .await?;
        Ok(if changed.matched_count == 1 {
            WriteDisposition::Applied(applied_status)
        } else {
            WriteDisposition::Superseded
        })
    }
}
