verus! {

pub open spec fn home_backup_version_rule(version: i32, accepted: bool) -> bool {
    accepted == (version == 1)
}

pub open spec fn home_backup_id_rule(record_id: &str, envelope_id: &str, accepted: bool) -> bool {
    accepted == (record_id@ == envelope_id@)
}

pub open spec fn home_backup_envelope_rule(
    observed_fields: usize, encoded_fields: usize, fields: Seq<Option<bool>>, accepted: bool,
) -> bool {
    accepted == (
        observed_fields == encoded_fields && fields.len() == encoded_fields
        && (forall |i: int| 0 <= i < fields.len() ==> #[trigger] fields[i] == Some(true))
    )
}

pub open spec fn home_backup_restore_pins_rule(value: i64, pins: Option<u32>) -> bool {
    match pins {
        Some(count) => count as int == value as int,
        None => !(0 <= value <= u32::MAX as i64),
    }
}

pub open spec fn home_backup_error_message_rule(error: &HomeBackupError, message: Seq<char>) -> bool {
    message == match error {
        HomeBackupError::Invalid(reason) => "invalid home backup: "@ + reason@,
        HomeBackupError::Conflict => "home backup authority changed"@,
        HomeBackupError::Exhausted => "home backup counter exhausted"@,
        HomeBackupError::Unavailable => "home backup store unavailable"@,
        HomeBackupError::CommitUnknown => "home backup transaction outcome unknown"@,
    }
}

#[verifier::prophetic]
pub open spec fn home_backup_signed_counter_rule<E, Refusal: FnOnce() -> E>(
    value: u64, refusal: Refusal, stored: Result<i64, E>,
) -> bool {
    match stored {
        Ok(counter) => counter as int == value as int,
        Err(error) => value > i64::MAX as u64 && refusal.ensures((), error),
    }
}

#[verifier::prophetic]
pub open spec fn home_backup_stored_counter_rule<E, Refusal: FnOnce() -> E>(
    stored: i64, refusal: Refusal, counter: Result<u64, E>,
) -> bool {
    match counter {
        Ok(value) => value as int == stored as int,
        Err(error) => stored < 0 && refusal.ensures((), error),
    }
}

pub open spec fn home_backup_store_failure_rule(transient: bool, error: HomeBackupError) -> bool {
    error == if transient { HomeBackupError::Conflict } else { HomeBackupError::Unavailable }
}

pub open spec fn schedule_state_text(value: HomeBackupScheduleState) -> Seq<char> {
    match value {
        HomeBackupScheduleState::Active => "active"@,
        HomeBackupScheduleState::Retiring => "retiring"@,
        HomeBackupScheduleState::Erasing => "erasing"@,
        HomeBackupScheduleState::Restoring => "restoring"@,
        HomeBackupScheduleState::Closed => "closed"@,
    }
}

pub open spec fn schedule_state_name_rule(value: HomeBackupScheduleState, name: &str) -> bool {
    name@ == schedule_state_text(value)
}

pub open spec fn stored_schedule_state_rule(name: &str, value: Option<HomeBackupScheduleState>) -> bool {
    match value {
        Some(value) => name@ == schedule_state_text(value),
        None => forall |value: HomeBackupScheduleState| name@ != #[trigger] schedule_state_text(value),
    }
}

pub open spec fn backup_state_text(value: HomeBackupState) -> Seq<char> {
    match value {
        HomeBackupState::Requested => "requested"@,
        HomeBackupState::Creating => "creating"@,
        HomeBackupState::Ready => "ready"@,
        HomeBackupState::Failed => "failed"@,
        HomeBackupState::Expiring => "expiring"@,
        HomeBackupState::Deleted => "deleted"@,
    }
}

pub open spec fn backup_state_name_rule(value: HomeBackupState, name: &str) -> bool {
    name@ == backup_state_text(value)
}

pub open spec fn stored_backup_state_rule(name: &str, value: Option<HomeBackupState>) -> bool {
    match value {
        Some(value) => name@ == backup_state_text(value),
        None => forall |value: HomeBackupState| name@ != #[trigger] backup_state_text(value),
    }
}

pub open spec fn backup_failure_text(value: HomeBackupFailure) -> Seq<char> {
    match value {
        HomeBackupFailure::SourceChanged => "source_changed"@,
        HomeBackupFailure::CopyTimedOut => "copy_timed_out"@,
        HomeBackupFailure::SourceUnavailable => "source_unavailable"@,
        HomeBackupFailure::CopyUnavailable => "copy_unavailable"@,
        HomeBackupFailure::CopyMissing => "copy_missing"@,
        HomeBackupFailure::CaptureCancelled => "capture_cancelled"@,
    }
}

pub open spec fn backup_failure_name_rule(value: HomeBackupFailure, name: &str) -> bool {
    name@ == backup_failure_text(value)
}

pub open spec fn stored_backup_failure_rule(name: &str, value: Option<HomeBackupFailure>) -> bool {
    match value {
        Some(value) => name@ == backup_failure_text(value),
        None => forall |value: HomeBackupFailure| name@ != #[trigger] backup_failure_text(value),
    }
}

pub open spec fn retention_class_text(value: HomeBackupRetentionClass) -> Seq<char> {
    match value {
        HomeBackupRetentionClass::Short => "short"@,
        HomeBackupRetentionClass::Hourly => "hourly"@,
        HomeBackupRetentionClass::Daily => "daily"@,
    }
}

pub open spec fn retention_class_name_rule(value: HomeBackupRetentionClass, name: &str) -> bool {
    name@ == retention_class_text(value)
}

pub open spec fn stored_retention_class_rule(name: &str, value: Option<HomeBackupRetentionClass>) -> bool {
    match value {
        Some(value) => name@ == retention_class_text(value),
        None => forall |value: HomeBackupRetentionClass| name@ != #[trigger] retention_class_text(value),
    }
}

#[verifier::prophetic]
pub open spec fn home_backup_signed_counter_one_answer<E, F: FnOnce() -> E>(
    value: u64, refusal: F,
) -> bool {
    (value > i64::MAX as u64) ==> {
        &&& refusal.requires(())
        &&& exists |answer: E| #[trigger] refusal.ensures((), answer)
        &&& forall |one: E, other: E|
            #[trigger] refusal.ensures((), one) && #[trigger] refusal.ensures((), other)
                ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn home_backup_stored_counter_one_answer<E, F: FnOnce() -> E>(
    stored: i64, refusal: F,
) -> bool {
    (stored < 0) ==> {
        &&& refusal.requires(())
        &&& exists |answer: E| #[trigger] refusal.ensures((), answer)
        &&& forall |one: E, other: E|
            #[trigger] refusal.ensures((), one) && #[trigger] refusal.ensures((), other)
                ==> one == other
    }
}
}
