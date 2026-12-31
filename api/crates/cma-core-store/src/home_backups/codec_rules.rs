//! Acceptance rules for the Home Backup BSON envelope.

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

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures home_backup_envelope_count_rule(observed_fields, encoded_fields, accepted)
))]
pub fn home_backup_envelope_count_matches(observed_fields: usize, encoded_fields: usize) -> bool {
    observed_fields == encoded_fields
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
