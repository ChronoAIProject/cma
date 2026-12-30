//! MongoDB reads for provider bindings and retained key history.
use crate::rules::binding_key_rules::{binding_conflict, unique_index};
use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use layer2_core::sandbox::store::SandboxStoreError;

mod admission;
mod commands;
mod key_classification;
mod readback;

pub use commands::{BindingFenceStore, FenceError};
pub use key_classification::{
    require_history_barrier, BindingKeyHistory, BindingKeyReader, CurrentOrBarrier,
};
pub use readback::{binding_by_id, conversation_by_id, conversation_for_agent, conversation_page};

// Proof open — Prove the refusal chosen from the startup index observation.
#[doc(hidden)]
pub fn require_unique_index(verified: bool) -> Result<(), SandboxStoreError> {
    unique_index(verified).map_err(|reason| SandboxStoreError::Unavailable(reason.into()))
}

// Proof open — Bind the already verified MongoDB duplicate and transient codes to the exact store error.
#[doc(hidden)]
pub fn binding_driver_error(error: mongodb::error::Error) -> SandboxStoreError {
    let duplicate = is_duplicate_key(&error);
    let transient = !duplicate && is_transient(&error);
    if binding_conflict(duplicate, transient) {
        SandboxStoreError::Conflict
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}
