//! Session-taking steps for Sandbox transactions.

use layer2_core::sandbox::store::SandboxStoreError;

use crate::sandbox_storage::event_append::EventAppendError;

#[doc(hidden)]
pub mod candidate_owner_rules;
pub mod channel_reuse;
pub mod image_update_admission;
#[doc(hidden)]
pub mod image_update_permit;
pub mod launch_repair_receipt;
#[doc(hidden)]
pub mod lost_create_rules;
#[doc(hidden)]
pub mod operation_claim_rules;
#[doc(hidden)]
pub mod operation_completion_rules;
#[doc(hidden)]
pub mod operation_phase_rules;
#[doc(hidden)]
pub mod operation_step_rules;
#[doc(hidden)]
pub mod pause_publication;
#[doc(hidden)]
pub mod pause_roster;
#[doc(hidden)]
pub mod pause_source;
#[doc(hidden)]
pub mod phase_write_rules;
#[doc(hidden)]
pub mod receiver_incarnation_rules;
#[doc(hidden)]
pub mod stop_receipt_rules;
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

impl From<EventAppendError> for ApplyError {
    // formal: no decision — Keep the refusal and the driver error of the event write as they are.
    fn from(error: EventAppendError) -> Self {
        match error {
            EventAppendError::Domain(error) => Self::Domain(error),
            EventAppendError::Driver(error) => Self::Driver(error),
        }
    }
}

pub mod workspace_repository_failure_rules;
