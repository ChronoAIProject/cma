//! Destructive effects are admitted durably and settled only with exact evidence.
use cma_sandbox_domain::home_backup::{
    increment, HomeBackup, HomeBackupDeletionMode, HomeBackupDeletionObservation, HomeBackupError,
    HomeBackupLease,
};
use cma_types::{operation_keys::DeterministicKeyTree, seconds_from_rfc3339};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::codec::{backup_document, read_backup, read_schedule, schedule_document, signed};
use super::expiry_rules::{
    home_backup_claim_times_allowed, home_backup_claim_window, home_backup_deletion_window,
    home_backup_erasure_parent_allowed, home_backup_retention_ended, HomeBackupTimeTest,
};
use super::{failed, malformed};
use crate::legacy_history::rules::legacy_history_match;

/// A checked deletion that is not yet written.
pub struct PlannedDeletion {
    next: HomeBackup,
    row: Document,
    filter: Document,
}

// formal: core — Refuse a claim whose times are not canonical, before any session opens. | home_backups::expiry_rules::home_backup_claim_times_allowed
pub fn check_claim_times(now: &str, until: &str) -> Result<(), HomeBackupError> {
    if home_backup_claim_times_allowed(seconds_from_rfc3339(now), seconds_from_rfc3339(until)) {
        Ok(())
    } else {
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    }
}

// formal: blocked — Derive the replayable lease token. | cma_types key tree and UUID v5 | The journal reader still expects a UUID. | home_backup_expiry::a_lease_token_replays_only_at_the_same_claim
pub fn lease_token(identity: &str, holder: &str, fence: u64, action: &str) -> String {
    let key = DeterministicKeyTree::new(identity, identity, fence)
        .provider_mutation_key(action, holder, fence);
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, key.as_str().as_bytes()).to_string()
}

// formal: blocked — Let the database parse one timestamp and yield null for any other text. | MongoDB aggregation | The rules supply the text or the stored path. | home_backup_expiry::the_filters_keep_their_exact_documents
fn date(value: &str) -> Document {
    doc! {"$dateFromString":{"dateString":value,"onError":null,"onNull":null}}
}

// formal: blocked — Encode one proved time comparison. | MongoDB aggregation | An absent clock is the clock of the database. | home_backup_expiry::the_filters_keep_their_exact_documents
pub(super) fn compare(test: HomeBackupTimeTest<'_>) -> Document {
    let clock = test
        .clock
        .map_or(Bson::from("$$NOW"), |now| Bson::from(date(now)));
    let mut comparison = Document::new();
    comparison.insert(test.operator, vec![Bson::from(date(test.time)), clock]);
    comparison
}

// formal: core — Select an unpinned backup whose earlier lease has ended while the new one still runs. | home_backups::expiry_rules::home_backup_claim_window
pub fn claim_filter(now: &str, until: &str) -> Document {
    let window = home_backup_claim_window(now, until);
    let [after_server, after_caller] = window.new_lease.map(compare);
    let ended: Vec<Document> = window.old_lease.map(compare).into();
    doc! {"restore_pins":0,"$expr":{"$and":[
        after_server,
        after_caller,
        {"$or":[{"$eq":["$lease",null]},{"$and":ended}]}
    ]}}
}

// formal: core — Add the expiring rows and the ready or failed rows whose retention has ended. | home_backups::expiry_rules::home_backup_retention_ended
pub fn expiry_filter(now: &str, until: &str) -> Document {
    let mut filter = claim_filter(now, until);
    let ended: Vec<Document> = home_backup_retention_ended(now).map(compare).into();
    filter.insert(
        "$or",
        vec![
            doc! {"state":"expiring"},
            doc! {"state":{"$in":["ready","failed"]},"$expr":{"$and":ended}},
        ],
    );
    filter
}

// formal: no decision — Build the lease and forward the stored backup to the domain claim.
fn claim_next(
    previous: &HomeBackup,
    mode: HomeBackupDeletionMode,
    now: &str,
    holder: &str,
    until: &str,
) -> Result<HomeBackup, HomeBackupError> {
    previous.claim_deletion(
        mode,
        now,
        HomeBackupLease {
            holder: holder.into(),
            token: lease_token(
                &previous.id,
                holder,
                previous.next_fence,
                "claim-backup-expiry",
            ),
            fence: previous.next_fence,
            expires_at: until.into(),
        },
    )
}

// formal: blocked — Add the exact identity, revision and fence of the backup that was read. | BSON | The codec refuses a counter outside the signed range. | home_backup_expiry::the_filters_keep_their_exact_documents
fn exact_claim(filter: &mut Document, value: &HomeBackup) -> Result<(), HomeBackupError> {
    filter.insert("_id", &value.id);
    filter.insert("revision", signed(value.revision).map_err(malformed)?);
    filter.insert("next_fence", signed(value.next_fence).map_err(malformed)?);
    Ok(())
}

// formal: core — Claim the next due backup, or an expiring one, only after both times are canonical. | home_backups::expiry_rules::home_backup_claim_times_allowed
pub async fn claim_expiry(
    backups: &Collection<Document>,
    now: &str,
    holder: &str,
    until: &str,
) -> Result<Option<HomeBackup>, HomeBackupError> {
    check_claim_times(now, until)?;
    claim_first(backups, expiry_filter(now, until), now, holder, until).await
}

// formal: core — Claim only a backup that is already expiring, after both times are canonical. | home_backups::expiry_rules::home_backup_claim_times_allowed
pub async fn claim_expiring(
    backups: &Collection<Document>,
    now: &str,
    holder: &str,
    until: &str,
) -> Result<Option<HomeBackup>, HomeBackupError> {
    check_claim_times(now, until)?;
    let mut filter = claim_filter(now, until);
    filter.insert("state", "expiring");
    claim_first(backups, filter, now, holder, until).await
}

// formal: core — Replace the first matching row only while it is unchanged. | legacy_history::rules::legacy_history_match
async fn claim_first(
    backups: &Collection<Document>,
    mut filter: Document,
    now: &str,
    holder: &str,
    until: &str,
) -> Result<Option<HomeBackup>, HomeBackupError> {
    let Some(row) = backups
        .find_one(filter.clone())
        .sort(doc! {"retention.expires_at":1,"_id":1})
        .await
        .map_err(failed)?
    else {
        return Ok(None);
    };
    let previous = read_backup(row).map_err(malformed)?;
    let next = claim_next(
        &previous,
        HomeBackupDeletionMode::Expiry,
        now,
        holder,
        until,
    )?;
    exact_claim(&mut filter, &previous)?;
    let result = backups
        .replace_one(filter, backup_document(&next).map_err(malformed)?)
        .await
        .map_err(failed)?;
    if !legacy_history_match(result.matched_count) {
        return Err(HomeBackupError::Conflict);
    }
    Ok(Some(next))
}

/// Claim one backup for erasure. The caller opens, commits or aborts the transaction.
// formal: core — Require the erasing schedule in the same transaction, then replace the backup and its schedule. | home_backups::expiry_rules::home_backup_erasure_parent_allowed
pub async fn claim_erasure(
    backups: &Collection<Document>,
    schedules: &Collection<Document>,
    backup_id: &str,
    now: &str,
    holder: &str,
    until: &str,
    session: &mut ClientSession,
) -> Result<HomeBackup, HomeBackupError> {
    let row = backups
        .find_one(doc! {"_id":backup_id})
        .session(&mut *session)
        .await
        .map_err(failed)?
        .ok_or(HomeBackupError::Conflict)?;
    let previous = read_backup(row).map_err(malformed)?;
    let row = schedules
        .find_one(doc! {"_id":&previous.sandbox_id})
        .session(&mut *session)
        .await
        .map_err(failed)?
        .ok_or(HomeBackupError::Conflict)?;
    let parent = read_schedule(row).map_err(malformed)?;
    if !home_backup_erasure_parent_allowed(
        parent.state,
        parent.in_flight.is_some(),
        parent.lease.is_some(),
    ) {
        return Err(HomeBackupError::Conflict);
    }
    let next = claim_next(
        &previous,
        HomeBackupDeletionMode::Erasure,
        now,
        holder,
        until,
    )?;
    let row = backup_document(&next).map_err(malformed)?;
    let mut filter = claim_filter(now, until);
    exact_claim(&mut filter, &previous)?;
    let stored = backup_document(&previous).map_err(malformed)?;
    filter.insert("state", stored.get("state").cloned());
    let result = backups
        .replace_one(filter, row)
        .session(&mut *session)
        .await
        .map_err(failed)?;
    if !legacy_history_match(result.matched_count) {
        return Err(HomeBackupError::Conflict);
    }
    // Write the schedule too, so a concurrent state/fence change cannot
    // pass using a transaction's older snapshot of the admission row.
    let mut updated = parent.clone();
    updated.revision = increment(parent.revision)?;
    let result = schedules
        .replace_one(
            doc! {
                "_id":&parent.id,"state":"erasing",
                "revision":signed(parent.revision).map_err(malformed)?,
                "next_fence":signed(parent.next_fence).map_err(malformed)?
            },
            schedule_document(&updated).map_err(malformed)?,
        )
        .session(&mut *session)
        .await
        .map_err(failed)?;
    if !legacy_history_match(result.matched_count) {
        return Err(HomeBackupError::Conflict);
    }
    Ok(next)
}

/// Check the observed deletion against its claim, before any session opens.
// formal: core — Record the deletion only under the same running lease and after it was observed. | home_backups::expiry_rules::home_backup_deletion_window
pub fn plan_deletion(
    claimed: &HomeBackup,
    observation: &HomeBackupDeletionObservation,
    now: &str,
) -> Result<PlannedDeletion, HomeBackupError> {
    let next = claimed.complete_deletion(observation, now)?;
    let lease = claimed.lease.as_ref().ok_or(HomeBackupError::Conflict)?;
    let window: Vec<Document> = home_backup_deletion_window(now, &observation.observed_at)
        .map(compare)
        .into();
    let mut filter = doc! {
        "state": "expiring",
        "restore_pins": 0,
        "lease.holder": &lease.holder,
        "lease.token": &lease.token,
        "lease.fence": signed(lease.fence).map_err(malformed)?,
        "$expr":{"$and":window}
    };
    exact_claim(&mut filter, claimed)?;
    let row = backup_document(&next).map_err(malformed)?;
    Ok(PlannedDeletion { next, row, filter })
}

impl PlannedDeletion {
    // formal: no decision — Return the filter for the claimed row.
    pub fn filter(&self) -> &Document {
        &self.filter
    }

    /// Write the deletion. The caller opens, commits or aborts the transaction.
    // formal: core — Accept the deletion only when it replaced the claimed row. | legacy_history::rules::legacy_history_match
    pub async fn publish(
        self,
        backups: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<HomeBackup, HomeBackupError> {
        let result = backups
            .replace_one(self.filter, self.row)
            .session(&mut *session)
            .await
            .map_err(failed)?;
        if !legacy_history_match(result.matched_count) {
            return Err(HomeBackupError::Conflict);
        }
        Ok(self.next)
    }
}
