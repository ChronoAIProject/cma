//! Capture publication changes the schedule and its backup in one transaction.
use cma_sandbox_domain::home_backup::{
    increment, HomeBackup, HomeBackupClaim, HomeBackupError, HomeBackupInFlight, HomeBackupLease,
    HomeBackupPhase, HomeBackupSchedule,
};
use cma_types::seconds_from_rfc3339;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::capture_rules::{
    home_backup_capture_due, home_backup_capture_fixes_retention,
    home_backup_capture_intent_matches, home_backup_capture_lease, home_backup_capture_live,
    home_backup_capture_period, home_backup_capture_plan_allowed,
    home_backup_capture_schedule_matches, home_backup_capture_step_allowed,
    home_backup_capture_takeover_allowed, HomeBackupCaptureLease,
};
use super::codec::{backup_document, read_backup, read_schedule, schedule_document, signed};
use super::expiry::{compare, lease_token};
use super::retention;
use super::{failed, malformed};
use crate::legacy_history::rules::legacy_history_match;

/// A checked claim of a due schedule that is not yet written.
pub struct PlannedCaptureClaim {
    schedule: HomeBackupSchedule,
    filter: Document,
    now: u64,
    holder: String,
    until: String,
}

/// A checked new capture that is not yet written.
pub struct PlannedCapture {
    claimed: HomeBackupSchedule,
    schedule: HomeBackupSchedule,
    backup: HomeBackup,
}

/// A checked capture step that is not yet written.
pub struct PlannedCaptureStep {
    claimed: HomeBackupSchedule,
    previous: HomeBackup,
    schedule: HomeBackupSchedule,
    backup: HomeBackup,
}

// formal: core — Bind the write to the running lease of the record that was read. | home_backups::capture_rules::home_backup_capture_live
fn live(lease: &HomeBackupLease, now: &str) -> Result<Document, HomeBackupError> {
    let running: Vec<Document> = home_backup_capture_live(now).map(compare).into();
    Ok(doc! {
        "lease.holder": &lease.holder,
        "lease.token": &lease.token,
        "lease.fence": signed(lease.fence).map_err(malformed)?,
        "$expr": {"$and": running}
    })
}

// formal: core — Match the claimed active schedule while its lease runs. | home_backups::capture_rules::home_backup_capture_live
pub fn schedule_fence(value: &HomeBackupSchedule, now: &str) -> Result<Document, HomeBackupError> {
    value.validate()?;
    seconds_from_rfc3339(now).ok_or(HomeBackupError::Invalid("noncanonical timestamp"))?;
    let lease = value.lease.as_ref().ok_or(HomeBackupError::Conflict)?;
    let mut filter = live(lease, now)?;
    filter.insert("_id", &value.id);
    filter.insert("revision", signed(value.revision).map_err(malformed)?);
    filter.insert("state", "active");
    Ok(filter)
}

// formal: core — Match the claimed backup while its lease runs. | home_backups::capture_rules::home_backup_capture_live
pub fn backup_fence(value: &HomeBackup, now: &str) -> Result<Document, HomeBackupError> {
    value.validate()?;
    let lease = value.lease.as_ref().ok_or(HomeBackupError::Conflict)?;
    let mut filter = live(lease, now)?;
    filter.insert("_id", &value.id);
    filter.insert("revision", signed(value.revision).map_err(malformed)?);
    Ok(filter)
}

// formal: core — Select an active schedule that is due and has no running lease. | home_backups::capture_rules::home_backup_capture_due
pub fn due_filter(until: &str) -> Document {
    let [due, _, ended] = home_backup_capture_due(until).map(compare);
    doc! {"state":"active","$expr":{"$and":[
        due,
        {"$or":[{"$eq":["$lease",null]},ended]}
    ]}}
}

// formal: core — Claim exactly the schedule that was read while it is still due and the new lease runs. | home_backups::capture_rules::home_backup_capture_due
pub fn claim_filter(
    previous: &HomeBackupSchedule,
    until: &str,
) -> Result<Document, HomeBackupError> {
    let [due, running, ended] = home_backup_capture_due(until).map(compare);
    Ok(doc! {
        "_id": &previous.id,
        "revision": signed(previous.revision).map_err(malformed)?,
        "state": "active",
        "$expr": {"$and":[
            due,
            running,
            {"$or":[{"$eq":["$lease",null]},ended]}
        ]},
        "next_fence": signed(previous.next_fence).map_err(malformed)?
    })
}

// formal: core — Take over exactly the unfinished backup that was read, after its lease has ended. | home_backups::capture_rules::home_backup_capture_due
pub fn takeover_filter(previous: &HomeBackup, until: &str) -> Result<Document, HomeBackupError> {
    let [_, _, ended] = home_backup_capture_due(until).map(compare);
    Ok(doc! {
        "_id": &previous.id,
        "revision": signed(previous.revision).map_err(malformed)?,
        "$expr": {"$or":[{"$eq":["$lease",null]},ended]}
    })
}

/// Read the next due schedule and plan its claim, before any session opens.
// formal: core — Plan a claim only for a period that has not ended. | home_backups::capture_rules::home_backup_capture_period
pub async fn plan_claim(
    schedules: &Collection<Document>,
    now: &str,
    holder: &str,
    until: &str,
) -> Result<Option<PlannedCaptureClaim>, HomeBackupError> {
    let started =
        home_backup_capture_period(seconds_from_rfc3339(now), seconds_from_rfc3339(until))?;
    let candidate = schedules
        .find_one(due_filter(until))
        .sort(doc! {"next_due_at":1,"_id":1})
        .await
        .map_err(failed)?;
    let Some(row) = candidate else {
        return Ok(None);
    };
    let previous = read_schedule(row).map_err(malformed)?;
    let mut schedule = previous.clone();
    schedule.claim(
        now,
        HomeBackupLease {
            holder: holder.into(),
            token: lease_token(
                &previous.id,
                holder,
                previous.next_fence,
                "claim-capture-schedule",
            ),
            fence: previous.next_fence,
            expires_at: until.into(),
        },
    )?;
    Ok(Some(PlannedCaptureClaim {
        filter: claim_filter(&previous, until)?,
        schedule,
        now: started,
        holder: holder.into(),
        until: until.into(),
    }))
}

// formal: core — Give an unfinished backup to the new holder and advance both counters. | home_backups::capture_rules::home_backup_capture_takeover_allowed
pub fn take_over(
    previous: &HomeBackup,
    schedule_id: &str,
    now: u64,
    holder: &str,
    until: &str,
) -> Result<HomeBackup, HomeBackupError> {
    let lease_ends = previous
        .lease
        .as_ref()
        .and_then(|lease| seconds_from_rfc3339(&lease.expires_at));
    if !home_backup_capture_takeover_allowed(previous, schedule_id, lease_ends, now) {
        return Err(HomeBackupError::Conflict);
    }
    let mut next = previous.clone();
    next.lease = Some(HomeBackupLease {
        holder: holder.into(),
        token: lease_token(
            &previous.id,
            holder,
            previous.next_fence,
            "claim-backup-capture",
        ),
        fence: previous.next_fence,
        expires_at: until.into(),
    });
    next.next_fence = increment(previous.next_fence)?;
    next.revision = increment(previous.revision)?;
    Ok(next)
}

impl PlannedCaptureClaim {
    /// Write the claim. The caller opens, commits or aborts the transaction.
    // formal: core — Accept the claim only when it replaced the schedule and any unfinished backup that were read. | legacy_history::rules::legacy_history_match
    pub async fn publish(
        self,
        schedules: &Collection<Document>,
        backups: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<HomeBackupClaim, HomeBackupError> {
        let schedule = self.schedule;
        let result = schedules
            .replace_one(
                self.filter,
                schedule_document(&schedule).map_err(malformed)?,
            )
            .session(&mut *session)
            .await
            .map_err(failed)?;
        if !legacy_history_match(result.matched_count) {
            return Err(HomeBackupError::Conflict);
        }
        let Some(flight) = &schedule.in_flight else {
            return Ok(HomeBackupClaim {
                schedule,
                backup: None,
            });
        };
        let row = backups
            .find_one(doc! {"_id":&flight.backup_id})
            .session(&mut *session)
            .await
            .map_err(failed)?
            .ok_or(HomeBackupError::Invalid("in-flight backup absent"))?;
        let previous = read_backup(row).map_err(malformed)?;
        let next = take_over(&previous, &schedule.id, self.now, &self.holder, &self.until)?;
        let result = backups
            .replace_one(
                takeover_filter(&previous, &self.until)?,
                backup_document(&next).map_err(malformed)?,
            )
            .session(&mut *session)
            .await
            .map_err(failed)?;
        if !legacy_history_match(result.matched_count) {
            return Err(HomeBackupError::Conflict);
        }
        Ok(HomeBackupClaim {
            schedule,
            backup: Some(next),
        })
    }
}

/// Plan the first record of a claimed capture, before any session opens.
// formal: core — Accept only a pristine request of the leased schedule and hand it the schedule's lease. | home_backups::capture_rules::home_backup_capture_plan_allowed
pub fn plan_capture(
    claim: &HomeBackupClaim,
    backup: &HomeBackup,
) -> Result<PlannedCapture, HomeBackupError> {
    backup.validate()?;
    if !home_backup_capture_plan_allowed(&claim.schedule, claim.backup.is_some(), backup) {
        return Err(HomeBackupError::Conflict);
    }
    let mut schedule = claim.schedule.clone();
    schedule.revision = increment(schedule.revision)?;
    schedule.in_flight = Some(HomeBackupInFlight {
        backup_id: backup.id.clone(),
        phase: HomeBackupPhase::Requested,
        started_at: backup.cut.requested_at.clone(),
    });
    let mut backup = backup.clone();
    let lease = schedule.lease.as_ref().ok_or(HomeBackupError::Conflict)?;
    backup.lease = Some(HomeBackupLease {
        holder: lease.holder.clone(),
        token: lease_token(&backup.id, &lease.holder, 1, "claim-backup-capture"),
        fence: 1,
        expires_at: lease.expires_at.clone(),
    });
    backup.next_fence = 2;
    Ok(PlannedCapture {
        claimed: claim.schedule.clone(),
        schedule,
        backup,
    })
}

impl PlannedCapture {
    // formal: no decision — Return the planned records.
    pub fn records(&self) -> (&HomeBackupSchedule, &HomeBackup) {
        (&self.schedule, &self.backup)
    }

    /// Write the new capture. The caller opens, commits or aborts the transaction.
    // formal: core — Insert the backup only when the claimed schedule was replaced. | legacy_history::rules::legacy_history_match
    pub async fn publish(
        self,
        schedules: &Collection<Document>,
        backups: &Collection<Document>,
        now: &str,
        session: &mut ClientSession,
    ) -> Result<HomeBackupClaim, HomeBackupError> {
        let result = schedules
            .replace_one(
                schedule_fence(&self.claimed, now)?,
                schedule_document(&self.schedule).map_err(malformed)?,
            )
            .session(&mut *session)
            .await
            .map_err(failed)?;
        if !legacy_history_match(result.matched_count) {
            return Err(HomeBackupError::Conflict);
        }
        backups
            .insert_one(backup_document(&self.backup).map_err(malformed)?)
            .session(&mut *session)
            .await
            .map_err(failed)?;
        Ok(HomeBackupClaim {
            schedule: self.schedule,
            backup: Some(self.backup),
        })
    }
}

/// Plan the next record of a running capture, before any session opens.
// formal: core — Keep the claimed intent, move forward, and settle both leases together. | home_backups::capture_rules::home_backup_capture_lease
pub fn plan_step(
    claim: &HomeBackupClaim,
    schedule: &HomeBackupSchedule,
    backup: &HomeBackup,
) -> Result<PlannedCaptureStep, HomeBackupError> {
    let previous = claim.backup.as_ref().ok_or(HomeBackupError::Conflict)?;
    // External effects may only publish to the same immutable capture intent.
    if !home_backup_capture_schedule_matches(&claim.schedule, schedule)
        || !home_backup_capture_intent_matches(previous, backup)
        || !home_backup_capture_step_allowed(
            &claim.schedule,
            previous.state,
            schedule,
            backup.state,
        )
    {
        return Err(HomeBackupError::Conflict);
    }
    let mut schedule = schedule.clone();
    let mut backup = backup.clone();
    schedule.revision = increment(claim.schedule.revision)?;
    backup.revision = increment(previous.revision)?;
    match home_backup_capture_lease(&claim.schedule, previous, &schedule, &backup) {
        HomeBackupCaptureLease::Keep => {}
        HomeBackupCaptureLease::Release => {
            schedule.lease = None;
            backup.lease = None;
        }
        HomeBackupCaptureLease::Refuse => return Err(HomeBackupError::Conflict),
    }
    schedule.validate()?;
    backup.validate()?;
    Ok(PlannedCaptureStep {
        claimed: claim.schedule.clone(),
        previous: previous.clone(),
        schedule,
        backup,
    })
}

impl PlannedCaptureStep {
    // formal: no decision — Return the planned records.
    pub fn records(&self) -> (&HomeBackupSchedule, &HomeBackup) {
        (&self.schedule, &self.backup)
    }

    /// Fix the retention of a ready backup and of its history before its own record is stored.
    // formal: core — Write the history only for a ready backup, on the session of the step. | home_backups::capture_rules::home_backup_capture_fixes_retention
    async fn fix_retention(
        &mut self,
        backups: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<(), HomeBackupError> {
        if home_backup_capture_fixes_retention(self.backup.state) {
            retention::publish(backups, &mut self.backup, session).await?;
        }
        Ok(())
    }

    /// Write the step. The caller opens, commits or aborts the transaction.
    // formal: core — Accept the step only when it replaced both claimed records. | legacy_history::rules::legacy_history_match
    pub async fn publish(
        mut self,
        schedules: &Collection<Document>,
        backups: &Collection<Document>,
        now: &str,
        session: &mut ClientSession,
    ) -> Result<HomeBackupClaim, HomeBackupError> {
        let result = schedules
            .replace_one(
                schedule_fence(&self.claimed, now)?,
                schedule_document(&self.schedule).map_err(malformed)?,
            )
            .session(&mut *session)
            .await
            .map_err(failed)?;
        if !legacy_history_match(result.matched_count) {
            return Err(HomeBackupError::Conflict);
        }
        self.fix_retention(backups, &mut *session).await?;
        let result = backups
            .replace_one(
                backup_fence(&self.previous, now)?,
                backup_document(&self.backup).map_err(malformed)?,
            )
            .session(&mut *session)
            .await
            .map_err(failed)?;
        if !legacy_history_match(result.matched_count) {
            return Err(HomeBackupError::Conflict);
        }
        Ok(HomeBackupClaim {
            schedule: self.schedule,
            backup: Some(self.backup),
        })
    }
}
