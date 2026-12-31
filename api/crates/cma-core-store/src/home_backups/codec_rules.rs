//! Acceptance rules for the Home Backup BSON envelope.

use cma_kit_mongo::integer::{signed_value, unsigned_value};
use cma_sandbox_domain::home_backup::HomeBackupError;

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
    requires refusal.requires(()),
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
    requires refusal.requires(()),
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
