//! Session-taking steps for Sandbox transactions.

use layer2_core::sandbox::store::SandboxStoreError;

use crate::sandbox_storage::event_append::EventAppendError;

pub mod channel_reuse;
pub mod image_update_admission;
pub mod launch_repair_receipt;
#[doc(hidden)]
pub mod operation_completion_rules;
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

impl From<EventAppendError> for ApplyError {
    // formal: no decision — Keep the refusal and the driver error of the event write as they are.
    fn from(error: EventAppendError) -> Self {
        match error {
            EventAppendError::Domain(error) => Self::Domain(error),
            EventAppendError::Driver(error) => Self::Driver(error),
        }
    }
}
