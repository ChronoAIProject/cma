pub use super::clock_value::{backup_timestamp_rule, backup_timestamp_value, deletion_timestamp};
use vstd::prelude::proof_decl;

verus! {

pub open spec fn backup_control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn backup_identifier_rule(value: &str, result: Result<(), HomeBackupError>) -> bool {
    result == if backup_identifier_view(value@) { Ok(()) } else {
        Err(HomeBackupError::Invalid("invalid identifier"))
    }
}

pub open spec fn backup_identifier_view(text: Seq<char>) -> bool {
    text.len() > 0 && !text[0].is_whitespace() && !text.last().is_whitespace()
        && !(exists|i: int| 0 <= i < text.len() && backup_control(#[trigger] text[i]))
}

pub open spec fn backup_counter_rule(value: u64, result: Result<(), HomeBackupError>) -> bool {
    result == if 0 < value <= i64::MAX as u64 {
        Ok(())
    } else {
        Err(HomeBackupError::Invalid("invalid counter"))
    }
}

pub open spec fn backup_lease_fields_rule(
    fence: u64, expires_at: &str, result: Result<(), HomeBackupError>,
) -> bool {
    if !backup_counter_rule(fence, Ok(())) {
        result == Err(HomeBackupError::Invalid("invalid counter"))
    } else {
        match backup_timestamp_value(expires_at@) {
                Ok(_) => result == Ok(()),
                Err(error) => result == Err(error),
            }
    }
}

pub open spec fn backup_retirement_rule(
    schedule: &HomeBackupSchedule, result: &Result<HomeBackupRetirementPlan, HomeBackupError>,
) -> bool {
    match schedule.state {
        HomeBackupScheduleState::Retiring => *result == Ok(HomeBackupRetirementPlan::Existing(*schedule)),
        HomeBackupScheduleState::Active => {
            if schedule.next_fence >= i64::MAX as u64 || schedule.revision >= i64::MAX as u64 {
                *result == Err(HomeBackupError::Exhausted)
            } else {
                match result {
                    Ok(HomeBackupRetirementPlan::Advance(next)) => {
                        &&& next.state is Retiring
                        &&& next.next_fence as int == schedule.next_fence as int + 1
                        &&& next.revision as int == schedule.revision as int + 1
                        &&& next.id == schedule.id
                        &&& next.home == schedule.home
                        &&& next.next_due_at == schedule.next_due_at
                        &&& next.last_ready_at == schedule.last_ready_at
                        &&& next.last_ready_backup_id == schedule.last_ready_backup_id
                        &&& next.lease == schedule.lease
                        &&& next.in_flight == schedule.in_flight
                    },
                    _ => false,
                }
            }
        },
        _ => *result == Err(HomeBackupError::Conflict),
    }
}

pub open spec fn backup_holder_split(holder: Seq<char>, split: Option<(&str, &str)>) -> bool {
    match split {
        Some((prefix, suffix)) => holder == prefix@ + seq![':'] + suffix@
            && !(exists|i: int| 0 <= i < suffix@.len() && #[trigger] suffix@[i] == ':'),
        None => !(exists|i: int| 0 <= i < holder.len() && #[trigger] holder[i] == ':'),
    }
}

#[verifier::prophetic]
pub open spec fn backup_lease_rule<Attempt, Token>(
    lease: &HomeBackupLease, split: Option<(&str, &str)>, parse_attempt: Attempt, parse_token: Token,
    result: Result<(), HomeBackupError>,
) -> bool
where
    Attempt: FnOnce(&str) -> bool,
    Token: FnOnce(&str) -> bool,
{
    match split {
        None => result == Err(HomeBackupError::Invalid("invalid lease holder")),
        Some((deployment, attempt)) => {
            if !backup_identifier_rule(deployment, Ok(())) {
                result == Err(HomeBackupError::Invalid("invalid identifier"))
            } else {
                exists|valid: bool| #[trigger] parse_attempt.ensures((attempt,), valid) && if !valid {
                    result == Err(HomeBackupError::Invalid("invalid holder attempt"))
                } else {
                    exists|valid: bool, token: &str| token@ == lease.token@
                        && #[trigger] parse_token.ensures((token,), valid) && if !valid {
                            result == Err(HomeBackupError::Invalid("invalid lease token"))
                        } else {
                            exists|expiry: &str| expiry@ == lease.expires_at@
                                && #[trigger] backup_lease_fields_rule(lease.fence, expiry, result)
                        }
                }
            }
        },
    }
}

#[verifier::prophetic]
pub open spec fn backup_authority_rule<Validate>(
    lease: &Option<HomeBackupLease>, next: u64, validate: Validate, result: Result<(), HomeBackupError>,
) -> bool
where Validate: FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
{
    match lease {
        None => result == Ok(()),
        Some(current) => exists|checked: Result<(), HomeBackupError>| #[trigger] validate.ensures((current,), checked)
            && match checked {
                Err(error) => result == Err(error),
                Ok(()) if current.fence < next => result == Ok(()),
                Ok(()) => result == Err(HomeBackupError::Invalid("lease exceeds fence high water")),
            },
    }
}

pub open spec fn backup_schedule_claim_counters(
    schedule: &HomeBackupSchedule, lease: &HomeBackupLease,
    result: &Result<HomeBackupScheduleClaim, HomeBackupError>,
) -> bool {
    if schedule.next_fence >= i64::MAX as u64 || schedule.revision >= i64::MAX as u64 {
        *result == Err(HomeBackupError::Exhausted)
    } else {
        result is Ok && {
            let claim = result->Ok_0;
            claim.next_fence as int == schedule.next_fence as int + 1
                && claim.revision as int == schedule.revision as int + 1
                && claim.lease == *lease
        }
    }
}

#[verifier::prophetic]
pub open spec fn backup_checked_schedule_offer<Validate>(
    schedule: &HomeBackupSchedule, at: u64, lease: &HomeBackupLease, validate: Validate,
    result: &Result<HomeBackupScheduleClaim, HomeBackupError>,
) -> bool
where Validate: FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
{
    exists|offered: &HomeBackupLease, checked: Result<(), HomeBackupError>|
        *offered == *lease && #[trigger] validate.ensures((offered,), checked)
        && match checked {
            Err(error) => *result == Err(error),
            Ok(()) => match backup_timestamp_value(lease.expires_at@) {
                    Err(error) => *result == Err(error),
                    Ok(until) if until <= at || lease.fence != schedule.next_fence =>
                        *result == Err(HomeBackupError::Conflict),
                    Ok(_) => backup_schedule_claim_counters(schedule, lease, result),
                },
        }
}

#[verifier::prophetic]
pub open spec fn backup_schedule_claim_rule<Validate>(
    schedule: &HomeBackupSchedule, now: &str, lease: &HomeBackupLease, validate: Validate,
    result: &Result<HomeBackupScheduleClaim, HomeBackupError>,
) -> bool
where Validate: FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
{
    match backup_timestamp_value(now@) {
            Err(error) => *result == Err(error),
            Ok(at) if !(schedule.state is Active) => *result == Err(HomeBackupError::Conflict),
            Ok(at) => match backup_timestamp_value(schedule.next_due_at@) {
                    Err(error) => *result == Err(error),
                    Ok(time) if time > at => *result == Err(HomeBackupError::Conflict),
                    Ok(_) => match schedule.lease {
                        None => backup_checked_schedule_offer(schedule, at, lease, validate, result),
                        Some(previous) => match backup_timestamp_value(previous.expires_at@) {
                            Ok(deadline) if deadline > at => *result == Err(HomeBackupError::Conflict),
                            _ => backup_checked_schedule_offer(schedule, at, lease, validate, result),
                        },
                    },
                },
        }
}

pub open spec fn backup_schedule_prefix_rule(
    schedule: &HomeBackupSchedule, result: Result<(), HomeBackupError>,
) -> bool {
    let home = schedule.home;
    let fields_valid = backup_identifier_view(schedule.id@) && backup_identifier_view(home.mode@)
        && backup_identifier_view(home.home_source_id@) && backup_identifier_view(home.home_identity@)
        && (home.source_reference is None || backup_identifier_view(home.source_reference->Some_0@));
    if !fields_valid {
        result == Err(HomeBackupError::Invalid("invalid identifier"))
    } else {
        match backup_timestamp_value(schedule.next_due_at@) {
                Err(error) => result == Err(error),
                Ok(_) if !backup_counter_rule(schedule.revision, Ok(())) || !backup_counter_rule(schedule.next_fence, Ok(())) =>
                    result == Err(HomeBackupError::Invalid("invalid counter")),
                Ok(_) if (schedule.last_ready_at is Some) != (schedule.last_ready_backup_id is Some) =>
                    result == Err(HomeBackupError::Invalid("incomplete latest ready point")),
                Ok(_) => match (schedule.last_ready_at, schedule.last_ready_backup_id) {
                    (Some(last_ready), Some(last_id)) =>
                        match backup_timestamp_value(last_ready@) {
                                Err(error) => result == Err(error),
                                Ok(_) if !backup_identifier_view(last_id@) =>
                                    result == Err(HomeBackupError::Invalid("invalid identifier")),
                                Ok(_) => result == Ok(()),
                            },
                    _ => result == Ok(()),
                },
            }
    }
}

pub open spec fn backup_schedule_closed_result(
    schedule: &HomeBackupSchedule, result: Result<(), HomeBackupError>,
) -> bool {
    if schedule.state is Closed && (schedule.lease is Some || schedule.in_flight is Some) {
        result == Err(HomeBackupError::Invalid("closed schedule retains capture authority"))
    } else {
        result == Ok(())
    }
}

pub open spec fn backup_schedule_suffix_rule(
    schedule: &HomeBackupSchedule, result: Result<(), HomeBackupError>,
) -> bool {
    match schedule.in_flight {
        Some(flight) if !backup_identifier_view(flight.backup_id@) =>
            result == Err(HomeBackupError::Invalid("invalid identifier")),
        Some(flight) => match backup_timestamp_value(flight.started_at@) {
                Err(error) => result == Err(error),
                Ok(_) => backup_schedule_closed_result(schedule, result),
            },
        None => backup_schedule_closed_result(schedule, result),
    }
}

#[verifier::prophetic]
pub open spec fn backup_schedule_validation_rule<Validate>(
    schedule: &HomeBackupSchedule, validate: Validate, result: Result<(), HomeBackupError>,
) -> bool
where Validate: FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
{
    exists|prefix: Result<(), HomeBackupError>| #[trigger] backup_schedule_prefix_rule(schedule, prefix)
        && match prefix {
            Err(error) => result == Err(error),
            Ok(()) => exists|authority: Result<(), HomeBackupError>|
                #[trigger] backup_authority_rule(&schedule.lease, schedule.next_fence, validate, authority)
                && match authority {
                    Err(error) => result == Err(error),
                    Ok(()) => backup_schedule_suffix_rule(schedule, result),
                },
        }
}

pub open spec fn backup_optional_identifier(value: Option<String>) -> bool {
    value is None || backup_identifier_view(value->Some_0@)
}

pub open spec fn backup_counter_in_range(value: u64) -> bool {
    0 < value <= i64::MAX as u64
}

/// Every field that is checked before the custody keys is present and in range.
pub open spec fn backup_named_and_counted(backup: &HomeBackup, identity: &str) -> bool {
    let source = backup.source;
    let storage = backup.storage;
    &&& backup_identifier_view(backup.sandbox_id@) && backup_counter_in_range(backup.epoch)
    &&& backup.id@ == identity@
    &&& backup_identifier_view(source.home_source_id@) && backup_identifier_view(source.home_identity@)
    &&& backup_identifier_view(source.runtime_version@) && backup_identifier_view(source.boot_id@)
    &&& backup_counter_in_range(source.runtime_generation) && backup_counter_in_range(backup.revision)
    &&& backup_counter_in_range(backup.next_fence)
    &&& backup_identifier_view(storage.snapshot_name@) && backup_identifier_view(storage.snapshot_class@)
    &&& backup_optional_identifier(storage.source_reference)
    &&& backup_optional_identifier(backup.custody.encryption_key_version_id)
}

pub open spec fn backup_record_fields_rule(
    backup: &HomeBackup, identity: &str, distinct: usize, result: Result<(), HomeBackupError>,
) -> bool {
    let source = backup.source;
    let storage = backup.storage;
    let keys = backup.custody.auth_key_ids@;
    let source_named = backup_identifier_view(source.home_source_id@) && backup_identifier_view(source.home_identity@)
        && backup_identifier_view(source.runtime_version@) && backup_identifier_view(source.boot_id@);
    let counted = backup_counter_in_range(source.runtime_generation) && backup_counter_in_range(backup.revision)
        && backup_counter_in_range(backup.next_fence);
    let storage_named = backup_identifier_view(storage.snapshot_name@) && backup_identifier_view(storage.snapshot_class@)
        && backup_optional_identifier(storage.source_reference)
        && backup_optional_identifier(backup.custody.encryption_key_version_id)
        && forall|i: int| 0 <= i < keys.len() ==> backup_identifier_view((#[trigger] keys[i])@);
    result == if !backup_identifier_view(backup.sandbox_id@) {
        Err(HomeBackupError::Invalid("invalid identifier"))
    } else if !backup_counter_in_range(backup.epoch) {
        Err(HomeBackupError::Invalid("invalid counter"))
    } else if backup.id@ != identity@ {
        Err(HomeBackupError::Invalid("non-deterministic backup identity"))
    } else if !source_named {
        Err(HomeBackupError::Invalid("invalid identifier"))
    } else if !counted {
        Err(HomeBackupError::Invalid("invalid counter"))
    } else if !storage_named {
        Err(HomeBackupError::Invalid("invalid identifier"))
    } else if distinct != keys.len() {
        Err(HomeBackupError::Invalid("duplicate custody key identity"))
    } else if storage.restore_size_bytes == Some(0u64) {
        Err(HomeBackupError::Invalid("empty restore size"))
    } else {
        Ok(())
    }
}

pub open spec fn backup_record_state_rule(
    backup: &HomeBackup, result: Result<(), HomeBackupError>,
) -> bool {
    let ready = backup.state is Ready;
    let failed = backup.state is Failed;
    let reasons_allowed = failed || backup.state is Expiring || backup.state is Deleted;
    let erased = backup.state is Deleted;
    if ready && (backup.cut.ready_at is None || backup.storage.source_reference is None) {
        result == Err(HomeBackupError::Invalid("completed backup lacks evidence"))
    } else if (failed && backup.failure is None) || (!reasons_allowed && backup.failure is Some) {
        result == Err(HomeBackupError::Invalid("failure state and reason disagree"))
    } else if !ready && backup.restore_pins != 0 {
        result == Err(HomeBackupError::Invalid("unavailable backup retains restore pins"))
    } else if erased != (backup.erasure is Some) {
        result == Err(HomeBackupError::Invalid("erasure receipt and state disagree"))
    } else {
        match backup.erasure {
            None => result == Ok(()),
            Some(receipt) => match backup_timestamp_value(receipt.erased_at@) {
                    Err(error) => result == Err(error),
                    Ok(_) if !backup_identifier_view(receipt.receipt@) =>
                        result == Err(HomeBackupError::Invalid("invalid identifier")),
                    Ok(_) => result == Ok(()),
                },
        }
    }
}

pub open spec fn backup_capture_window_rule(
    backup: &HomeBackup, requested: u64, expires: u64, captured: Option<u64>,
    result: Result<(), HomeBackupError>,
) -> bool {
    match backup.cut.ready_at {
        None => result == if expires as int - (requested as int) < 0
            || expires as int - (requested as int) > MAX_RETENTION_SECONDS {
                Err(HomeBackupError::Invalid("unbounded pending capture"))
            } else {
                Ok(())
            },
        Some(text) => match backup_timestamp_value(text@) {
                Err(error) => result == Err(error),
                Ok(ready) if captured is None => result == Err(HomeBackupError::Invalid("ready point lacks capture time")),
                Ok(ready) => result == if ready < captured->Some_0
                    || expires as int - (ready as int) < 0
                    || expires as int - (ready as int) > MAX_RETENTION_SECONDS {
                        Err(HomeBackupError::Invalid("invalid ready point or retention deadline"))
                    } else {
                        Ok(())
                    },
            },
    }
}

pub open spec fn backup_capture_history_rule(
    backup: &HomeBackup, result: Result<(), HomeBackupError>,
) -> bool {
    match backup_timestamp_value(backup.cut.requested_at@) {
        Err(error) => result == Err(error),
        Ok(requested) => match backup_timestamp_value(backup.retention.expires_at@) {
            Err(error) => result == Err(error),
            Ok(expires) => match backup.cut.source_creation_time {
                None => backup_capture_window_rule(backup, requested, expires, None, result),
                Some(text) => match backup_timestamp_value(text@) {
                    Err(error) => result == Err(error),
                    Ok(captured) if captured < requested =>
                        result == Err(HomeBackupError::Invalid("capture predates request")),
                    Ok(captured) => backup_capture_window_rule(backup, requested, expires, Some(captured), result),
                },
            },
        },
    }
}

}
