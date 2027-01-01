//! Stored Home Backup records.

pub mod capture;
#[doc(hidden)]
pub mod capture_rules;
pub mod codec;
#[doc(hidden)]
pub mod codec_rules;
pub mod discovery;
#[doc(hidden)]
pub mod discovery_rules;
pub mod expiry;
#[doc(hidden)]
pub mod expiry_rules;
pub mod retention;
#[doc(hidden)]
pub mod retention_rules;
pub mod retirement;
#[doc(hidden)]
pub mod retirement_rules;
pub mod store;
#[doc(hidden)]
pub mod store_rules;

use cma_kit_mongo::transactions::is_transient;
use cma_sandbox_domain::home_backup::HomeBackupError;
use cma_types::StoreError;

// formal: core — Map a MongoDB transient reply to the original conflict and other replies to unavailable. | MongoDB driver error | cma_kit_mongo reads the transient label. | home_backups::codec_rules::home_backup_store_failure
fn failed(error: mongodb::error::Error) -> HomeBackupError {
    codec_rules::home_backup_store_failure(is_transient(&error))
}

// formal: no decision — Return the original fixed malformed record error.
fn malformed(_: StoreError) -> HomeBackupError {
    HomeBackupError::Invalid("invalid stored home backup")
}
