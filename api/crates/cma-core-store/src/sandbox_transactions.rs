//! Session-taking steps for Sandbox transactions.

use layer2_core::sandbox::store::SandboxStoreError;

pub mod channel_reuse;
#[doc(hidden)]
pub mod pause_publication;
#[doc(hidden)]
pub mod pause_source;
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
