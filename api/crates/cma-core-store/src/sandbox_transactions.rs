//! Session-taking steps for Sandbox transactions.

use cma_kit_mongo::guarded::GuardedWriteError;
use layer2_core::sandbox::store::SandboxStoreError;

use crate::sandbox_storage::event_append::EventAppendError;

pub mod aggregate_commit;
pub mod channel_reuse;
pub mod command_revival;
#[doc(hidden)]
pub mod command_revival_rules;
pub mod command_successor;
#[doc(hidden)]
pub mod command_successor_rules;
pub mod image_update_admission;
pub mod image_update_batch;
#[doc(hidden)]
pub mod image_update_batch_rules;
pub mod image_update_followup;
#[doc(hidden)]
pub mod image_update_followup_rules;
#[doc(hidden)]
pub mod image_update_permit;
#[doc(hidden)]
pub mod image_update_permit_rules;
pub mod image_update_permits;
pub mod image_update_publication;
#[doc(hidden)]
pub mod image_update_publication_rules;
pub mod image_update_recovery;
#[doc(hidden)]
pub mod image_update_recovery_rules;
pub mod image_update_reopen;
#[doc(hidden)]
pub mod image_update_reopen_rules;
pub mod image_update_request;
#[doc(hidden)]
pub mod image_update_request_rules;
pub mod image_update_terminal;
#[doc(hidden)]
pub mod image_update_terminal_rules;
pub mod launch_grant_repair;
pub mod launch_repair_readback;
pub mod launch_repair_receipt;
pub mod lifecycle_command;
#[doc(hidden)]
pub mod lifecycle_command_rules;
pub mod lost_revive;
#[doc(hidden)]
pub mod lost_revive_rules;
#[doc(hidden)]
pub mod operation_claim_rules;
pub mod operation_claims;
pub mod operation_completion;
#[doc(hidden)]
pub mod operation_completion_rules;
pub mod operation_phase;
#[doc(hidden)]
pub mod operation_phase_rules;
pub mod operation_renewal;
pub mod operator_recovery;
#[doc(hidden)]
pub mod operator_recovery_rules;
pub mod operator_retirement;
#[doc(hidden)]
pub mod operator_retirement_rules;
#[doc(hidden)]
pub mod pause_outcome;
#[doc(hidden)]
pub mod pause_outcome_rules;
pub mod pause_publication;
#[doc(hidden)]
pub mod pause_roster;
#[doc(hidden)]
pub mod pause_source;
pub mod phase_write;
#[doc(hidden)]
pub mod phase_write_rules;
#[doc(hidden)]
pub mod receipt_reconciliation;
pub mod receiver_incarnation;
#[doc(hidden)]
pub mod receiver_incarnation_rules;
pub mod recovery_pause;
pub mod recovery_pause_rules;
pub mod repository_failure;
#[doc(hidden)]
pub mod retained_admission;
#[doc(hidden)]
pub mod retained_admission_rules;
pub mod retained_agents;
pub mod retirement_admission;
pub mod retirement_attempts;
pub mod retirement_entry;
pub mod retirement_finish;
pub mod retirement_publication;
pub mod retirement_seal;
pub mod retirement_writes;
pub mod revive_command_settlement;
#[doc(hidden)]
pub mod revive_command_settlement_rules;
pub mod revive_publication;
pub mod revive_rollback;
pub mod sandbox_save;
#[doc(hidden)]
pub mod sandbox_save_rules;
#[doc(hidden)]
pub mod stop_receipt_rules;
#[doc(hidden)]
pub mod stop_settlement;
#[doc(hidden)]
pub mod stop_settlement_query;
pub mod takeover_guards;
mod workspace_ready;

#[derive(Debug)]
pub enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<GuardedWriteError> for ApplyError {
    // formal: blocked — Keep the driver error and name an invalid guarded write as corrupt. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | stored_kinds::every_error_keeps_its_kind_and_text
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(message) => corrupt(message),
        }
    }
}

// formal: no decision — Construct the existing conflict.
pub(crate) fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

// formal: no decision — Keep the original error text in a corrupt-record error.
pub(crate) fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

// formal: no decision — Return the text of the standard conversion error.
pub(crate) fn fence_out_of_range() -> ApplyError {
    corrupt("out of range integral type conversion attempted")
}
impl From<EventAppendError> for ApplyError {
    // formal: blocked — Keep the refusal and the driver error of the event write as they are. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | stored_kinds::every_error_keeps_its_kind_and_text
    fn from(error: EventAppendError) -> Self {
        match error {
            EventAppendError::Domain(error) => Self::Domain(error),
            EventAppendError::Driver(error) => Self::Driver(error),
        }
    }
}
