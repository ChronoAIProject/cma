//! Acceptance rules for the Home Backup BSON envelope.

use cma_kit_mongo::integer::{signed_value, unsigned_value};
use cma_sandbox_domain::home_backup::{
    HomeBackupError, HomeBackupFailure, HomeBackupRetentionClass, HomeBackupScheduleState,
    HomeBackupState,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("codec_rules_spec.rs");

/// The exact BSON Int32 version used by the historical Home Backup records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HOME_BACKUP_SCHEMA_VERSION: i32 = 1;

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures home_backup_version_rule(version, accepted)
))]
pub fn home_backup_version_matches(version: i32) -> bool {
    version == HOME_BACKUP_SCHEMA_VERSION
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures home_backup_id_rule(record_id, envelope_id, accepted)
))]
pub fn home_backup_id_matches(record_id: &str, envelope_id: &str) -> bool {
    record_id == envelope_id
}

/// Require one present and equal lookup for every field in the encoded envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures home_backup_envelope_rule(observed_fields, encoded_fields, fields@, accepted)
))]
pub fn home_backup_envelope_matches(
    observed_fields: usize,
    encoded_fields: usize,
    fields: &[Option<bool>],
) -> bool {
    if observed_fields != encoded_fields || fields.len() != encoded_fields {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= fields.len(),
            observed_fields == encoded_fields, fields.len() == encoded_fields,
            forall |i: int| 0 <= i < index ==> #[trigger] fields@[i] == Some(true),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        if !matches!(fields[index], Some(true)) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(pins =>
    ensures home_backup_restore_pins_rule(value, pins)
))]
pub fn home_backup_restore_pins(value: i64) -> Option<u32> {
    if value < 0 || value > u32::MAX as i64 {
        return None;
    }
    Some(value as u32)
}

/// Preserve the Domain validation error text at the BSON boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(message =>
    ensures home_backup_error_message_rule(error, message@)
))]
pub fn home_backup_error_message(error: &HomeBackupError) -> String {
    match error {
        HomeBackupError::Invalid(reason) => {
            let mut message = "invalid home backup: ".to_owned();
            message.push_str(reason);
            message
        }
        HomeBackupError::Conflict => "home backup authority changed".to_owned(),
        HomeBackupError::Exhausted => "home backup counter exhausted".to_owned(),
        HomeBackupError::Unavailable => "home backup store unavailable".to_owned(),
        HomeBackupError::CommitUnknown => "home backup transaction outcome unknown".to_owned(),
    }
}

/// Rule — Store a counter unchanged when it fits a signed BSON integer. Otherwise use the caller's refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(stored =>
    requires home_backup_signed_counter_one_answer(value, refusal),
    ensures home_backup_signed_counter_rule(value, refusal, stored)
))]
pub fn home_backup_signed_counter<E>(value: u64, refusal: impl FnOnce() -> E) -> Result<i64, E> {
    match signed_value(value) {
        Some(stored) => Ok(stored),
        None => Err(refusal()),
    }
}

/// Rule — Read a stored counter unchanged unless it is negative. A negative one has only the caller's refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(counter =>
    requires home_backup_stored_counter_one_answer(stored, refusal),
    ensures home_backup_stored_counter_rule(stored, refusal, counter)
))]
pub fn home_backup_stored_counter<E>(stored: i64, refusal: impl FnOnce() -> E) -> Result<u64, E> {
    match unsigned_value(stored) {
        Some(counter) => Ok(counter),
        None => Err(refusal()),
    }
}

/// Rule — A transient MongoDB reply is a conflict. Every other failure makes the store unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures home_backup_store_failure_rule(transient, error)))]
pub fn home_backup_store_failure(transient: bool) -> HomeBackupError {
    if transient {
        HomeBackupError::Conflict
    } else {
        HomeBackupError::Unavailable
    }
}

/// The stored names of a schedule state, in their original order.
pub const SCHEDULE_STATE_NAMES: &[&str] = &["active", "retiring", "erasing", "restoring", "closed"];

// Rule — Give each schedule state its own stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures schedule_state_name_rule(value, name)))]
pub fn schedule_state_name(value: HomeBackupScheduleState) -> &'static str {
    match value {
        HomeBackupScheduleState::Active => "active",
        HomeBackupScheduleState::Retiring => "retiring",
        HomeBackupScheduleState::Erasing => "erasing",
        HomeBackupScheduleState::Restoring => "restoring",
        HomeBackupScheduleState::Closed => "closed",
    }
}

// Rule — Read a schedule state only from its exact stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures stored_schedule_state_rule(name, value)))]
pub fn stored_schedule_state(name: &str) -> Option<HomeBackupScheduleState> {
    if name == "active" {
        Some(HomeBackupScheduleState::Active)
    } else if name == "retiring" {
        Some(HomeBackupScheduleState::Retiring)
    } else if name == "erasing" {
        Some(HomeBackupScheduleState::Erasing)
    } else if name == "restoring" {
        Some(HomeBackupScheduleState::Restoring)
    } else if name == "closed" {
        Some(HomeBackupScheduleState::Closed)
    } else {
        None
    }
}

/// The stored names of a backup state, in their original order.
pub const BACKUP_STATE_NAMES: &[&str] = &[
    "requested",
    "creating",
    "ready",
    "failed",
    "expiring",
    "deleted",
];

// Rule — Give each backup state its own stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures backup_state_name_rule(value, name)))]
pub fn backup_state_name(value: HomeBackupState) -> &'static str {
    match value {
        HomeBackupState::Requested => "requested",
        HomeBackupState::Creating => "creating",
        HomeBackupState::Ready => "ready",
        HomeBackupState::Failed => "failed",
        HomeBackupState::Expiring => "expiring",
        HomeBackupState::Deleted => "deleted",
    }
}

// Rule — Read a backup state only from its exact stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures stored_backup_state_rule(name, value)))]
pub fn stored_backup_state(name: &str) -> Option<HomeBackupState> {
    if name == "requested" {
        Some(HomeBackupState::Requested)
    } else if name == "creating" {
        Some(HomeBackupState::Creating)
    } else if name == "ready" {
        Some(HomeBackupState::Ready)
    } else if name == "failed" {
        Some(HomeBackupState::Failed)
    } else if name == "expiring" {
        Some(HomeBackupState::Expiring)
    } else if name == "deleted" {
        Some(HomeBackupState::Deleted)
    } else {
        None
    }
}

/// The stored names of a backup failure, in their original order.
pub const BACKUP_FAILURE_NAMES: &[&str] = &[
    "source_changed",
    "copy_timed_out",
    "source_unavailable",
    "copy_unavailable",
    "copy_missing",
    "capture_cancelled",
];

// Rule — Give each backup failure its own stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures backup_failure_name_rule(value, name)))]
pub fn backup_failure_name(value: HomeBackupFailure) -> &'static str {
    match value {
        HomeBackupFailure::SourceChanged => "source_changed",
        HomeBackupFailure::CopyTimedOut => "copy_timed_out",
        HomeBackupFailure::SourceUnavailable => "source_unavailable",
        HomeBackupFailure::CopyUnavailable => "copy_unavailable",
        HomeBackupFailure::CopyMissing => "copy_missing",
        HomeBackupFailure::CaptureCancelled => "capture_cancelled",
    }
}

// Rule — Read a backup failure only from its exact stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures stored_backup_failure_rule(name, value)))]
pub fn stored_backup_failure(name: &str) -> Option<HomeBackupFailure> {
    if name == "source_changed" {
        Some(HomeBackupFailure::SourceChanged)
    } else if name == "copy_timed_out" {
        Some(HomeBackupFailure::CopyTimedOut)
    } else if name == "source_unavailable" {
        Some(HomeBackupFailure::SourceUnavailable)
    } else if name == "copy_unavailable" {
        Some(HomeBackupFailure::CopyUnavailable)
    } else if name == "copy_missing" {
        Some(HomeBackupFailure::CopyMissing)
    } else if name == "capture_cancelled" {
        Some(HomeBackupFailure::CaptureCancelled)
    } else {
        None
    }
}

/// The stored names of a retention class, in their original order.
pub const RETENTION_CLASS_NAMES: &[&str] = &["short", "hourly", "daily"];

// Rule — Give each retention class its own stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures retention_class_name_rule(value, name)))]
pub fn retention_class_name(value: HomeBackupRetentionClass) -> &'static str {
    match value {
        HomeBackupRetentionClass::Short => "short",
        HomeBackupRetentionClass::Hourly => "hourly",
        HomeBackupRetentionClass::Daily => "daily",
    }
}

// Rule — Read a retention class only from its exact stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures stored_retention_class_rule(name, value)))]
pub fn stored_retention_class(name: &str) -> Option<HomeBackupRetentionClass> {
    if name == "short" {
        Some(HomeBackupRetentionClass::Short)
    } else if name == "hourly" {
        Some(HomeBackupRetentionClass::Hourly)
    } else if name == "daily" {
        Some(HomeBackupRetentionClass::Daily)
    } else {
        None
    }
}
