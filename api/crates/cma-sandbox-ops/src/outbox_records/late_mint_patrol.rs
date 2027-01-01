//! Read, claim and end the late mint watches of settled debts.

use bson::Document;
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::outbox_watch_storage::{
    OwnerWatches, ReadWatch, WatchClaim, WatchFinish, WatchRows, WatchedRow,
};
use cma_types::{OutboxStatus, SHARD_BUCKET_COUNT};

use super::identity::nonempty;
use super::late_mint_watch::{
    decode_watch_candidate, encode_targets, ended_target, validate_closed_watch,
    LateMintWatchCandidate, LateMintWatchClaim, LateMintWatchOutcome, LateMintWatchTargetState,
    LATE_MINT_WATCH_FIELD,
};
use super::signed;
use crate::outbox_claim_rules::{claim_admitted, outbox_page, retry_due, OutboxPage};
use crate::outbox_custody_rules::custody_write_matched;
use crate::outbox_late_mint_patrol_rules::{
    next_watch_revision, open_watches, stored_watch_closed, watch_ends_exhausted,
    watch_ends_revoked, EmptyTarget, NextWatchRevision,
};
use crate::outbox_late_mint_watch_rules::{
    any_target_exhausted, target_was_exhausted, EndedTarget,
};
use crate::outbox_rules::outbox_claim_live;
use crate::outbox_shared_values::{SettlementGate, WriteDisposition};

/// First patrol delay after an unsettled DirectRevocation Mint settles empty
/// post-quiescence (~35s total from dispatch/activation).
pub const LATE_MINT_WATCH_INITIAL_DELAY_MS: i64 = 15_000;
/// Bounded post-settlement patrol horizon (24h). After this horizon, an empty
/// confirming read started at or after `expires_at_ms` marks remaining active
/// targets exhausted.
pub const LATE_MINT_WATCH_HORIZON_MS: i64 = 24 * 60 * 60 * 1_000;
/// Atomic claim lease duration for crash/restart recovery across replicas.
pub const LATE_MINT_WATCH_LEASE_MS: i64 = 30_000;

/// A row without a watch is closed. A row with one is closed only when the watch proves its end.
// formal: core — Distinguish an absent watch from an invalid BSON value and a document with a checked end. | outbox_late_mint_patrol_rules::stored_watch_closed
pub fn watch_is_closed(row: &Document) -> bool {
    let watch = row
        .get(LATE_MINT_WATCH_FIELD)
        .map(|raw| raw.as_document().map(validate_closed_watch));
    stored_watch_closed(watch)
}

/// Add every owner or linked row whose watch is still open to the unsettled debts of the owner.
// formal: core — Ask the rows of the owner first, then their companions, and keep the order. | outbox_late_mint_patrol_rules::open_watches
pub fn erasure_gate(mut gate: SettlementGate, watches: OwnerWatches) -> SettlementGate {
    for rows in [watches.rows, watches.companions] {
        let closed: Vec<bool> = rows.iter().map(|row: &WatchedRow| row.closed).collect();
        let open = open_watches(&closed);
        gate.unresolved
            .extend(open.into_iter().map(|place| rows[place].debt_key.clone()));
    }
    gate
}

/// The due watches of these shards. A damaged watch is reported and left where it is.
// formal: core — Refuse the page before the store is asked. | outbox_claim_rules::outbox_page
pub async fn due_watches(
    rows: WatchRows<'_>,
    shards: &[u16],
    now_ms: i64,
    limit: u16,
) -> Result<Vec<LateMintWatchCandidate>, WriterError> {
    match outbox_page(shards, SHARD_BUCKET_COUNT, limit) {
        OutboxPage::UnknownShard => return Err(WriterError::Invalid("outbox shard")),
        OutboxPage::TooLarge => return Err(WriterError::Invalid("outbox page size")),
        OutboxPage::Empty => return Ok(Vec::new()),
        OutboxPage::Read => {}
    }
    let mut watches = Vec::new();
    rows.each_due(shards, now_ms, limit, |row| {
        match decode_watch_candidate(&row) {
            Ok(watch) => watches.push(watch),
            Err(_) => tracing::warn!(
                debt_key = row.get_str("_id").unwrap_or("unknown"),
                "Skipping malformed late_mint_watch subdocument during patrol scan"
            ),
        }
    })
    .await?;
    Ok(watches)
}

/// Take a due watch for one patrol. Without a claim, somebody else has it or it has changed.
// formal: core — Check the member and the times, then name the next revision, before the store is asked, also through next_watch_revision. | outbox_claim_rules::claim_admitted
pub async fn claim_watch(
    rows: WatchRows<'_>,
    watch: &LateMintWatchCandidate,
    member: &str,
    now_ms: i64,
    lease_until_ms: i64,
) -> Result<Option<LateMintWatchClaim>, WriterError> {
    nonempty(member)?;
    if !claim_admitted(now_ms, lease_until_ms, watch.next_patrol_at_ms) {
        return Err(WriterError::Invalid("watch claim lease"));
    }
    let last = watch.claim_revision.map(signed).transpose()?;
    let revision = match next_watch_revision(
        last,
        watch.attempts,
        watch.stored_claim.is_some(),
        watch.stored_claim_revision.is_some(),
    ) {
        NextWatchRevision::Claim(revision) => revision,
        NextWatchRevision::Exhausted => {
            return Err(WriterError::Invalid("watch claim revision exhausted"))
        }
        NextWatchRevision::Missing => {
            return Err(WriterError::Invalid("watch claim revision missing"))
        }
    };
    let read = ReadWatch {
        debt_key: &watch.debt_key,
        sandbox_id: &watch.sandbox_id,
        owner_id: watch.owner_id.as_str(),
        shard_id: watch.shard_id,
        attempts: signed(watch.attempts)?,
        next_patrol_at_ms: watch.next_patrol_at_ms,
        stored_claim: watch.stored_claim.as_ref(),
        stored_claim_revision: watch.stored_claim_revision.as_ref(),
    };
    let claim = WatchClaim {
        debt_key: &watch.debt_key,
        member,
        revision,
        lease_until_ms,
    };
    let claimed = rows.claim(read, claim).await?;
    Ok(claimed.then(|| LateMintWatchClaim {
        debt_key: watch.debt_key.clone(),
        member: member.to_owned(),
        revision: revision as u64,
        lease_until_ms,
    }))
}

// formal: no decision — Borrow the claim with its revision as it is stored.
fn held(claim: &LateMintWatchClaim) -> Result<WatchClaim<'_>, WriterError> {
    Ok(WatchClaim {
        debt_key: &claim.debt_key,
        member: &claim.member,
        revision: signed(claim.revision)?,
        lease_until_ms: claim.lease_until_ms,
    })
}

/// Write the observed keys of the targets before the first deletion, so that a restart knows them.
// formal: core — Write nothing after the claim has ended, also through custody_write_matched. | outbox_rules::outbox_claim_live
pub async fn persist_observed_keys(
    rows: WatchRows<'_>,
    claim: &LateMintWatchClaim,
    targets: &[LateMintWatchTargetState],
    now_ms: i64,
) -> Result<WriteDisposition, WriterError> {
    if !outbox_claim_live(now_ms, claim.lease_until_ms) {
        return Ok(WriteDisposition::Superseded);
    }
    let targets = encode_targets(targets)?;
    let matched = rows.write_targets(held(claim)?, targets).await?;
    Ok(disposition(matched, OutboxStatus::Pending))
}

/// Write the end of one patrol under its claim.
// formal: core — Write nothing after the claim has ended, also through custody_write_matched. | outbox_rules::outbox_claim_live
pub async fn finish_watch(
    rows: WatchRows<'_>,
    claim: &LateMintWatchClaim,
    outcome: LateMintWatchOutcome,
    now_ms: i64,
) -> Result<WriteDisposition, WriterError> {
    if !outbox_claim_live(now_ms, claim.lease_until_ms) {
        return Ok(WriteDisposition::Superseded);
    }
    let held = held(claim)?;
    let (finish, status) = watch_finish(outcome, now_ms)?;
    let matched = rows.finish(held, finish, now_ms).await?;
    Ok(disposition(matched, status))
}

// formal: core — Exactly one matched row confirms the write. | outbox_custody_rules::custody_write_matched
fn disposition(matched: u64, status: OutboxStatus) -> WriteDisposition {
    if custody_write_matched(matched) {
        WriteDisposition::Applied(status)
    } else {
        WriteDisposition::Superseded
    }
}

/// What the end of a patrol writes, and the status that it reports.
// formal: core — Check each kind of end by its own evidence, also through watch_ends_exhausted. | outbox_late_mint_patrol_rules::watch_ends_revoked
pub fn watch_finish(
    outcome: LateMintWatchOutcome,
    now_ms: i64,
) -> Result<(WatchFinish, OutboxStatus), WriterError> {
    match outcome {
        LateMintWatchOutcome::Revoked {
            targets,
            revoked_keys,
        } => {
            let ended: Vec<EndedTarget> = targets.iter().map(ended_target).collect();
            if !watch_ends_revoked(revoked_keys.len(), &ended) {
                return Err(WriterError::Invalid("unclosed target in revoked watch"));
            }
            let finish = WatchFinish::Revoked {
                targets: encode_targets(&targets)?,
                revoked_keys,
                after_horizon: any_target_exhausted(&ended),
            };
            Ok((finish, OutboxStatus::Settled))
        }
        LateMintWatchOutcome::Reschedule {
            targets,
            next_patrol_at_ms,
            last_error,
        } => {
            if !retry_due(now_ms, next_patrol_at_ms) {
                return Err(WriterError::Invalid("watch retry due time"));
            }
            let finish = WatchFinish::Rescheduled {
                targets: targets.as_deref().map(encode_targets).transpose()?,
                next_patrol_at_ms,
                last_error: last_error.map(|error| error.as_str()),
            };
            Ok((finish, OutboxStatus::Pending))
        }
        LateMintWatchOutcome::Exhausted { targets } => {
            let empty: Vec<EmptyTarget> = targets.iter().map(empty_target).collect();
            if !watch_ends_exhausted(&empty) {
                return Err(WriterError::Invalid("unclosed target in exhausted watch"));
            }
            let finish = WatchFinish::Exhausted {
                targets: encode_targets(&targets)?,
            };
            Ok((finish, OutboxStatus::Settled))
        }
    }
}

// formal: core — Project the target's actual exhaustion and both recorded key counts. | outbox_late_mint_watch_rules::target_was_exhausted
fn empty_target(target: &LateMintWatchTargetState) -> EmptyTarget {
    EmptyTarget {
        exhausted: target_was_exhausted(target.status),
        observed_keys: target.observed_key_ids.len(),
        revoked_keys: target.revoked_key_ids.len(),
    }
}
