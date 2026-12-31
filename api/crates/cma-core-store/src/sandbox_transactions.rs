//! Session-taking steps for Sandbox transactions.

use layer2_core::sandbox::store::SandboxStoreError;

pub mod channel_reuse;
pub mod command_successor;
#[doc(hidden)]
pub mod command_successor_rules;
pub mod image_update_admission;
#[doc(hidden)]
pub mod image_update_permit;
pub mod launch_repair_receipt;
pub mod operator_retirement;
#[doc(hidden)]
pub mod operator_retirement_rules;
#[doc(hidden)]
pub mod pause_publication;
#[doc(hidden)]
pub mod pause_source;
pub mod revive_command_settlement;
#[doc(hidden)]
pub mod revive_command_settlement_rules;
pub mod launch_repair_readback;
#[doc(hidden)]
pub mod stop_settlement;
#[doc(hidden)]
pub mod stop_settlement_query;
mod workspace_ready;

#[derive(Debug)]
pub enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}
