//! The one reading of a stored Home Backup time.
use super::HomeBackupError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("clock_value_spec.rs");

/// Read a canonical time, or refuse it with the one reason every backup record uses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_timestamp_rule(value, result)))]
#[doc(hidden)]
pub fn timestamp(value: &str) -> Result<u64, HomeBackupError> {
    stored_timestamp(value)
}

/// The same reading for a check over several stored times.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_timestamp_rule(value, result)))]
#[doc(hidden)]
pub fn stored_timestamp(value: &str) -> Result<u64, HomeBackupError> {
    cma_types::seconds_from_rfc3339(value).ok_or(HomeBackupError::Invalid("noncanonical timestamp"))
}
