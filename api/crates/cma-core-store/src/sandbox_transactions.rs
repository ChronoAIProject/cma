//! Session-taking steps for Sandbox transactions.

use layer2_core::sandbox::store::SandboxStoreError;

mod channel_reuse;
#[doc(hidden)]
pub mod image_update_permit;
#[doc(hidden)]
pub mod pause_publication;
#[doc(hidden)]
pub mod pause_source;
#[doc(hidden)]
pub mod retirement_publication;
mod workspace_ready;

#[derive(Debug)]
pub enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}
