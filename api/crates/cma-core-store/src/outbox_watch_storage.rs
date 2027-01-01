//! Durable post-settlement late-key watch persisted atomically on settled
//! DirectRevocation Mint debt rows without extra collections or a migration.
//!
//! Each Mint target in `late_mint_watch.targets` tracks its own closure status
//! (`active` | `revoked` | `exhausted`) and persisted `observed_key_ids`
//! (written BEFORE the first DELETE so restart/rename cannot lose exact IDs).
//! The watch closes ONLY when every target meets its closure condition, and
//! physical account erasure blocks while any owner or linked row holds an
//! active or malformed watch.

use futures_util::StreamExt as _;
use layer2_core::SHARD_BUCKET_COUNT;
use mongodb::options::ReturnDocument;

use super::*;
use cma_sandbox_ops::outbox_rules::outbox_claim_live;

pub(super) use cma_sandbox_ops::outbox_records::late_mint_watch::settled_with_watch_fields;
use cma_sandbox_ops::outbox_records::late_mint_watch::{
    decode_watch_candidate, encode_targets, validate_closed_watch,
};
pub(crate) use cma_sandbox_ops::outbox_records::late_mint_watch::{
    LateMintTargetStatus, LateMintWatchCandidate, LateMintWatchClaim, LateMintWatchHandoff,
    LateMintWatchOutcome, LateMintWatchTarget, LateMintWatchTargetState, LATE_MINT_WATCH_FIELD,
};

#[cfg(test)]
#[path = "late_mint_watch/codec_tests.rs"]
mod codec_tests;
/// First patrol delay after an unsettled DirectRevocation Mint settles empty
/// post-quiescence (~35s total from dispatch/activation).
pub(crate) const LATE_MINT_WATCH_INITIAL_DELAY_MS: i64 = 15_000;
/// Bounded post-settlement patrol horizon (24h). After this horizon, an empty
/// confirming read started at or after `expires_at_ms` marks remaining active
/// targets exhausted.
pub(crate) const LATE_MINT_WATCH_HORIZON_MS: i64 = 24 * 60 * 60 * 1_000;
/// Atomic claim lease duration for crash/restart recovery across replicas.
pub(crate) const LATE_MINT_WATCH_LEASE_MS: i64 = 30_000;

fn watch_claim_available(now: Bson) -> Document {
    let revision = "$late_mint_watch.claim_revision";
    let attempts = "$late_mint_watch.attempts";
    let member = "$late_mint_watch.claim.member";
    let lease_until = "$late_mint_watch.claim.lease_until_ms";
    let valid_revision = doc! {"$and": [
        {"$in": [{"$type": revision}, ["int", "long"]]},
        {"$gt": [revision, 0_i64]},
        {"$lt": [revision, i64::MAX]},
    ]};
    let initial_revision = doc! {"$and": [
        {"$eq": [{"$type": revision}, "missing"]},
        {"$in": [{"$type": attempts}, ["int", "long"]]},
        {"$eq": [attempts, 0_i64]},
    ]};
    // Match nonempty(): at least one non-whitespace character and no controls.
    let valid_member = doc! {"$cond": [
        {"$eq": [{"$type": member}, "string"]},
        {"$regexMatch": {"input": member, "regex": r"\A\p{Z}*[^\p{Cc}\p{Z}][^\p{Cc}]*\z"}},
        false,
    ]};
    doc! {"$or": [
        {"$and": [
            {"$eq": [{"$type": "$late_mint_watch.claim"}, "missing"]},
            {"$or": [initial_revision, valid_revision.clone()]},
        ]},
        {"$and": [
            {"$eq": [{"$type": "$late_mint_watch.claim"}, "object"]},
            valid_revision,
            valid_member,
            {"$in": [{"$type": lease_until}, ["int", "long"]]},
            {"$gt": [lease_until, 0_i64]},
            {"$lte": [lease_until, now]},
        ]},
    ]}
}

fn exact_watch_field(path: &str, value: Option<&Bson>) -> Document {
    value.map_or_else(
        || doc! {"$eq": [{"$type": path}, "missing"]},
        |stored| doc! {"$eq": [path, {"$literal": stored.clone()}]},
    )
}

fn claim_guard_filter(claim: &LateMintWatchClaim) -> Result<Document, WriterError> {
    Ok(doc! {
        "_id": &claim.debt_key,
        "status": SETTLED.as_str(),
        "late_mint_watch.status": "active",
        "late_mint_watch.claim_revision": signed(claim.revision)?,
        "late_mint_watch.claim.member": &claim.member,
        "late_mint_watch.claim.lease_until_ms": claim.lease_until_ms,
        "$expr": {"$gt": ["$late_mint_watch.claim.lease_until_ms", {"$toLong": "$$NOW"}]},
    })
}

fn linked_carrier_keys(row: &Document) -> Vec<String> {
    let mut keys = Vec::new();
    if let Ok(key) = row.get_str("source_guard") {
        keys.push(key.to_owned());
    }
    for (doc_field, key_field) in [
        ("retirement_successor", "key"),
        ("guard_resolution", "successor_key"),
    ] {
        if let Ok(sub) = row.get_document(doc_field) {
            if let Ok(key) = sub.get_str(key_field) {
                keys.push(key.to_owned());
            }
        }
    }
    keys
}

impl OutboxDebtStore {
    /// Fail closed for account erasure: a row without `late_mint_watch` is
    /// closed; a row carrying `late_mint_watch` is closed ONLY when the watch
    /// parses cleanly as `revoked` or `exhausted`, has no active claim, every
    /// target is closed with zero remaining observed key IDs, and required
    /// terminal closure evidence (`expires_at_ms > created_at_ms`,
    /// `exhausted_at_ms >= expires_at_ms`, or valid `revoked_at_ms` +
    /// matching non-empty `revoked_keys`) is present and ordered.
    pub(in crate::store) fn watch_is_closed(row: &Document) -> bool {
        let Some(raw) = row.get(LATE_MINT_WATCH_FIELD) else {
            return true;
        };
        raw.as_document().is_some_and(validate_closed_watch)
    }

    /// Defense-in-depth MongoDB predicate for physical erasure `delete_many`:
    /// mirrors `watch_is_closed` terminal evidence and ordering invariants.
    pub(in crate::store) fn watch_closed_delete_predicate() -> Document {
        doc! {"$or": [
            {LATE_MINT_WATCH_FIELD: {"$exists": false}},
            {
                "late_mint_watch.status": "revoked",
                "late_mint_watch.claim": {"$exists": false},
                "$expr": {"$and": [
                    {"$in": [{"$type": "$late_mint_watch.created_at_ms"}, ["int", "long"]]},
                    {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
                    {"$in": [{"$type": "$late_mint_watch.revoked_at_ms"}, ["int", "long"]]},
                    {"$gt": ["$late_mint_watch.expires_at_ms", "$late_mint_watch.created_at_ms"]},
                    {"$gte": ["$late_mint_watch.revoked_at_ms", "$late_mint_watch.created_at_ms"]},
                    {"$isArray": "$late_mint_watch.revoked_keys"},
                    {"$gt": [{"$size": "$late_mint_watch.revoked_keys"}, 0]},
                ]},
            },
            {
                "late_mint_watch.status": "exhausted",
                "late_mint_watch.claim": {"$exists": false},
                "$expr": {"$and": [
                    {"$in": [{"$type": "$late_mint_watch.created_at_ms"}, ["int", "long"]]},
                    {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
                    {"$in": [{"$type": "$late_mint_watch.exhausted_at_ms"}, ["int", "long"]]},
                    {"$gt": ["$late_mint_watch.expires_at_ms", "$late_mint_watch.created_at_ms"]},
                    {"$gte": ["$late_mint_watch.exhausted_at_ms", "$late_mint_watch.expires_at_ms"]},
                ]},
            },
        ]}
    }

    /// Erasure-specific owner gate: blocks physical account erasure whenever
    /// any owner or linked debt is unsettled OR holds an active/malformed
    /// `late_mint_watch`. Ordinary Sandbox retirement remains unblocked.
    pub(in crate::store) async fn erasure_closed_for_owner(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<SettlementGate, WriterError> {
        let mut gate = self.settled_for_owner(tx, owner).await?;
        let mut cursor = self
            .rows
            .find(doc! {"owner_id": owner.as_str()})
            .session(&mut *tx)
            .await?;
        let mut linked_keys = std::collections::BTreeSet::new();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(row) = cursor.next(tx).await.transpose()? {
            let id = string(&row, "_id")?.to_owned();
            seen.insert(id.clone());
            if !Self::watch_is_closed(&row) {
                gate.unresolved.push(id);
            }
            for linked in linked_carrier_keys(&row) {
                linked_keys.insert(linked);
            }
        }
        for linked in linked_keys {
            if seen.contains(&linked) {
                continue;
            }
            if let Some(companion) = self.read(tx, &linked).await? {
                if !Self::watch_is_closed(&companion) {
                    gate.unresolved.push(linked);
                }
            }
        }
        Ok(gate)
    }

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
        let next = match watch.claim_revision {
            Some(revision) => signed(revision)?
                .checked_add(1)
                .ok_or(WriterError::Invalid("watch claim revision exhausted"))?,
            None if watch.attempts == 0
                && watch.stored_claim.is_none()
                && watch.stored_claim_revision.is_none() =>
            {
                1
            }
            None => return Err(WriterError::Invalid("watch claim revision missing")),
        };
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

    /// Durably persist observed exact provider key IDs onto the active watch
    /// targets BEFORE the first DELETE so restart or rename cannot lose them.
    pub(crate) async fn persist_late_mint_observed_keys(
        &self,
        claim: &LateMintWatchClaim,
        targets: &[LateMintWatchTargetState],
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        if !outbox_claim_live(now_ms, claim.lease_until_ms) {
            return Ok(WriteDisposition::Superseded);
        }
        let encoded = encode_targets(targets)?;
        let changed = self
            .rows
            .update_one(
                claim_guard_filter(claim)?,
                doc! {"$set": {"late_mint_watch.targets": encoded}},
            )
            .await?;
        Ok(if changed.matched_count == 1 {
            WriteDisposition::Applied(PENDING)
        } else {
            WriteDisposition::Superseded
        })
    }

    pub(crate) async fn finish_late_mint_watch(
        &self,
        claim: &LateMintWatchClaim,
        outcome: LateMintWatchOutcome,
        now_ms: i64,
    ) -> Result<WriteDisposition, WriterError> {
        if !outbox_claim_live(now_ms, claim.lease_until_ms) {
            return Ok(WriteDisposition::Superseded);
        }
        let mut filter = claim_guard_filter(claim)?;
        let mut set = Document::new();
        let mut unset = doc! {"late_mint_watch.claim": ""};
        let applied_status = match outcome {
            LateMintWatchOutcome::Revoked {
                targets,
                revoked_keys,
            } => {
                if revoked_keys.is_empty()
                    || !targets.iter().all(LateMintWatchTargetState::is_closed)
                {
                    return Err(WriterError::Invalid("unclosed target in revoked watch"));
                }
                if targets
                    .iter()
                    .any(|t| t.status == LateMintTargetStatus::Exhausted)
                {
                    filter.insert(
                        "$expr",
                        doc! {"$and": [
                            {"$gt": ["$late_mint_watch.claim.lease_until_ms", {"$toLong": "$$NOW"}]},
                            {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
                            {"$lte": ["$late_mint_watch.expires_at_ms", now_ms]},
                        ]},
                    );
                }
                set.insert("late_mint_watch.targets", encode_targets(&targets)?);
                set.insert("late_mint_watch.status", "revoked");
                set.insert("late_mint_watch.revoked_at_ms", now_ms);
                set.insert("late_mint_watch.revoked_keys", revoked_keys);
                unset.insert("late_mint_watch.last_error", "");
                SETTLED
            }
            LateMintWatchOutcome::Reschedule {
                targets,
                next_patrol_at_ms,
                last_error,
            } => {
                if next_patrol_at_ms <= now_ms {
                    return Err(WriterError::Invalid("watch retry due time"));
                }
                if let Some(targets) = targets {
                    set.insert("late_mint_watch.targets", encode_targets(&targets)?);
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
            LateMintWatchOutcome::Exhausted { targets } => {
                if !targets.iter().all(|t| {
                    t.status == LateMintTargetStatus::Exhausted
                        && t.observed_key_ids.is_empty()
                        && t.revoked_key_ids.is_empty()
                }) {
                    return Err(WriterError::Invalid("unclosed target in exhausted watch"));
                }
                filter.insert(
                    "$expr",
                    doc! {"$and": [
                        {"$gt": ["$late_mint_watch.claim.lease_until_ms", {"$toLong": "$$NOW"}]},
                        {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
                        {"$lte": ["$late_mint_watch.expires_at_ms", now_ms]},
                    ]},
                );
                set.insert("late_mint_watch.targets", encode_targets(&targets)?);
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
