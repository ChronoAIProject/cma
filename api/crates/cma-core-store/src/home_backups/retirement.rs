//! Retirement and late schedule discovery serialize on the schedule document.
use cma_sandbox_domain::home_backup::{HomeBackupError, HomeBackupHome, HomeBackupSchedule};
use mongodb::{
    bson::{doc, Document},
    options::ReturnDocument,
    Collection,
};

use super::codec::{read_schedule, schedule_document, signed};
use super::retirement_rules::{
    home_backup_retirement_action, home_backup_retirement_seed_allowed, HomeBackupRetirementAction,
    HomeBackupRetirementHome, HomeBackupRetirementSeed,
};
use super::{failed, malformed};

// formal: core — Apply the pristine seed check and the exact stored Home and state decision before the original schedule CAS. | home_backups::retirement_rules::home_backup_retirement_action
pub async fn retire_schedule(
    schedules: &Collection<Document>,
    seed: &HomeBackupSchedule,
) -> Result<HomeBackupSchedule, HomeBackupError> {
    validate_seed(seed)?;
    let sentinel = seed.retiring()?;
    schedules
        .update_one(
            doc! {"_id": &seed.id},
            doc! {"$setOnInsert": schedule_document(&sentinel).map_err(malformed)?},
        )
        .upsert(true)
        .await
        .map_err(failed)?;
    let previous = schedules
        .find_one(doc! {"_id": &seed.id})
        .await
        .map_err(failed)?
        .ok_or(HomeBackupError::Conflict)
        .and_then(|row| read_schedule(row).map_err(malformed))?;
    match home_backup_retirement_action(
        previous.state,
        retirement_home(&previous.home),
        retirement_home(&seed.home),
    ) {
        HomeBackupRetirementAction::Refuse => return Err(HomeBackupError::Conflict),
        HomeBackupRetirementAction::Replay => {
            previous.validate()?;
            return Ok(previous);
        }
        HomeBackupRetirementAction::Advance => (),
    }
    let next = previous.retiring()?;
    let mut fields = schedule_document(&next).map_err(malformed)?;
    fields.remove("_id");
    let row = schedules
        .find_one_and_update(
            doc! {
                "_id": &previous.id,
                "state": "active",
                "revision": signed(previous.revision).map_err(malformed)?,
                "next_fence": signed(previous.next_fence).map_err(malformed)?,
            },
            doc! {"$set": fields},
        )
        .return_document(ReturnDocument::After)
        .await
        .map_err(failed)?
        .ok_or(HomeBackupError::Conflict)?;
    read_schedule(row).map_err(malformed)
}

// formal: no decision — Borrow the stored home fields without changing the identity or reference.
pub(super) fn retirement_home(home: &HomeBackupHome) -> HomeBackupRetirementHome<'_> {
    HomeBackupRetirementHome {
        mode: &home.mode,
        source_id: &home.home_source_id,
        identity: &home.home_identity,
        reference: home.source_reference.as_deref(),
    }
}

// formal: core — Keep domain validation before checking the exact original retirement seed shape. | home_backups::retirement_rules::home_backup_retirement_seed_allowed
fn validate_seed(seed: &HomeBackupSchedule) -> Result<(), HomeBackupError> {
    seed.validate()?;
    let evidence = HomeBackupRetirementSeed {
        state: seed.state,
        revision: seed.revision,
        next_fence: seed.next_fence,
        has_lease: seed.lease.is_some(),
        has_in_flight: seed.in_flight.is_some(),
        has_last_ready_at: seed.last_ready_at.is_some(),
        has_last_ready_backup_id: seed.last_ready_backup_id.is_some(),
    };
    if home_backup_retirement_seed_allowed(evidence) {
        Ok(())
    } else {
        Err(HomeBackupError::Conflict)
    }
}
