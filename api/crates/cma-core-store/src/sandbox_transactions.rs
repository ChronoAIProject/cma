//! Session-taking steps for Sandbox transactions.

use layer2_core::sandbox::store::SandboxStoreError;

pub mod channel_reuse;
pub mod image_update_admission;
pub mod launch_repair_receipt;
#[doc(hidden)]
pub mod image_update_permit;
#[doc(hidden)]
pub mod stop_receipt_rules;
#[doc(hidden)]
pub mod stop_settlement;
#[doc(hidden)]
pub mod stop_settlement_query;
#[doc(hidden)]
pub mod pause_publication;
#[doc(hidden)]
pub mod pause_roster;
#[doc(hidden)]
pub mod pause_source;
mod workspace_ready;

#[derive(Debug)]
pub enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}
