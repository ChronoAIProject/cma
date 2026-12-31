use super::model::{backup_timestamp_value, deletion_timestamp};

verus! {

pub open spec fn home_backup_deletion_claim(
    record: &HomeBackup, mode: HomeBackupDeletionMode, now: &str,
    lease: &HomeBackupLease, result: &Result<HomeBackup, HomeBackupError>,
) -> bool {
    let at = deletion_timestamp(now@);
    let deadline = deletion_timestamp(record.retention.expires_at@);
    let previous_until = match record.lease {
        Some(old) => deletion_timestamp(old.expires_at@),
        None => None,
    };
    let until = deletion_timestamp(lease.expires_at@);
    let needs_retention = mode is Expiry && (record.state is Ready || record.state is Failed);
    let now = at->Some_0;
    let eligible = record.state is Expiring
        || mode is Erasure && !(record.state is Deleted)
        || needs_retention && deadline is Some && deadline->Some_0 <= now;
    let authority = eligible && record.restore_pins == 0 && lease.fence == record.next_fence
        && (previous_until is None || previous_until->Some_0 <= now);
    if at is None || needs_retention && deadline is None {
        *result == Err(HomeBackupError::Invalid("noncanonical timestamp"))
    } else if !authority {
        *result == Err(HomeBackupError::Conflict)
    } else if until is None {
        *result == Err(HomeBackupError::Invalid("noncanonical timestamp"))
    } else if until->Some_0 <= now {
        *result == Err(HomeBackupError::Conflict)
    } else if record.revision >= i64::MAX as u64 || record.next_fence >= i64::MAX as u64 {
        *result == Err(HomeBackupError::Exhausted)
    } else {
        match result {
            Ok(next) => {
                &&& next.state is Expiring
                &&& next.revision as int == record.revision as int + 1
                &&& next.next_fence as int == record.next_fence as int + 1
                &&& next.lease == Some(*lease)
                &&& next.id == record.id
                &&& next.sandbox_id == record.sandbox_id
                &&& next.epoch == record.epoch
                &&& next.source == record.source
                &&& next.cut == record.cut
                &&& next.storage == record.storage
                &&& next.custody == record.custody
                &&& next.retention == record.retention
                &&& next.restore_pins == record.restore_pins
                &&& next.failure == record.failure
                &&& next.erasure == record.erasure
            },
            Err(_) => false,
        }
    }
}

pub open spec fn home_backup_deletion_completion(
    record: &HomeBackup, observation: &HomeBackupDeletionObservation, now: &str,
    result: &Result<HomeBackup, HomeBackupError>,
) -> bool {
    match result {
        Ok(_) => deletion_completion_authority(record, observation, now, Ok(()))
            && deletion_completion_publication(record, observation, result),
        Err(error) => deletion_completion_authority(record, observation, now, Err(*error))
            || (deletion_completion_authority(record, observation, now, Ok(()))
                && deletion_completion_publication(record, observation, result)),
    }
}

pub open spec fn deletion_completion_authority(
    record: &HomeBackup, observation: &HomeBackupDeletionObservation, now: &str,
    result: Result<(), HomeBackupError>,
) -> bool {
    let source_agrees = match (record.storage.source_reference, observation.source_reference) {
        (None, None) => true,
        (Some(stored), Some(reported)) => stored@ == reported@,
        _ => false,
    };
    match backup_timestamp_value(now@) {
        Err(error) => result == Err(error),
        Ok(at) => match backup_timestamp_value(observation.observed_at@) {
            Err(error) => result == Err(error),
            Ok(observed) => match record.lease {
                Some(lease) if record.state is Expiring =>
                    match backup_timestamp_value(lease.expires_at@) {
                        Err(error) => result == Err(error),
                        Ok(deadline) if deadline <= at || !observation.absent || !source_agrees
                            || observation.snapshot_name@ != record.storage.snapshot_name@
                            || observed > at => result == Err(HomeBackupError::Conflict),
                        Ok(_) => match backup_timestamp_value(record.cut.requested_at@) {
                            Err(error) => result == Err(error),
                            Ok(capture) if observed < capture => result == Err(HomeBackupError::Conflict),
                            Ok(_) => result == Ok(()),
                        },
                    },
                _ => result == Err(HomeBackupError::Conflict),
            },
        },
    }
}

pub open spec fn deletion_completion_publication(
    record: &HomeBackup, observation: &HomeBackupDeletionObservation,
    result: &Result<HomeBackup, HomeBackupError>,
) -> bool {
    if record.revision >= i64::MAX as u64 {
        *result == Err(HomeBackupError::Exhausted)
    } else {
        match result {
            Ok(next) => {
                &&& next.state is Deleted
                &&& next.revision as int == record.revision as int + 1
                &&& next.lease is None
                &&& next.erasure is Some
                &&& next.erasure->Some_0.erased_at@ == observation.observed_at@
                &&& next.erasure->Some_0.receipt@ == observation.receipt@
                &&& next.id == record.id
                &&& next.sandbox_id == record.sandbox_id
                &&& next.epoch == record.epoch
                &&& next.next_fence == record.next_fence
                &&& next.source == record.source
                &&& next.cut == record.cut
                &&& next.storage == record.storage
                &&& next.custody == record.custody
                &&& next.retention == record.retention
                &&& next.restore_pins == record.restore_pins
                &&& next.failure == record.failure
            },
            Err(_) => false,
        }
    }
}

}
