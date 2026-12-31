//! Stored Home Backup records.

pub mod capture;
#[doc(hidden)]
pub mod capture_rules;
pub mod codec;
#[doc(hidden)]
pub mod codec_rules;
pub mod expiry;
#[doc(hidden)]
pub mod expiry_rules;
pub mod retention;
#[doc(hidden)]
pub mod retention_rules;
pub mod retirement;
#[doc(hidden)]
pub mod retirement_rules;

use cma_kit_mongo::transactions::is_transient;
use cma_sandbox_domain::home_backup::HomeBackupError;
use cma_types::StoreError;

// formal: core — Map a MongoDB transient reply to the original conflict and other replies to unavailable. | cma_kit_mongo::transactions::is_transient
fn failed(error: mongodb::error::Error) -> HomeBackupError {
    if is_transient(&error) {
        HomeBackupError::Conflict
    } else {
        HomeBackupError::Unavailable
    }
}

// formal: no decision — Return the original fixed malformed record error.
fn malformed(_: StoreError) -> HomeBackupError {
    HomeBackupError::Invalid("invalid stored home backup")
}
