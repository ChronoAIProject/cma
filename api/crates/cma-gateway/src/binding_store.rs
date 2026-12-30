//! MongoDB reads for provider bindings and retained key history.
use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use layer2_core::sandbox::store::SandboxStoreError;

mod key_classification;

pub use key_classification::{
    require_history_barrier, BindingKeyHistory, BindingKeyReader, CurrentOrBarrier,
};

// Proof open — Prove the refusal chosen from the startup index observation.
#[doc(hidden)]
pub fn require_unique_index(verified: bool) -> Result<(), SandboxStoreError> {
    if verified {
        Ok(())
    } else {
        Err(SandboxStoreError::Unavailable(
            "binding uniqueness is unverified; prepare schema and restart".into(),
        ))
    }
}

// Proof open — Bind the already verified MongoDB duplicate and transient codes to the exact store error.
#[doc(hidden)]
pub fn binding_driver_error(error: mongodb::error::Error) -> SandboxStoreError {
    if is_duplicate_key(&error) || is_transient(&error) {
        SandboxStoreError::Conflict
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}
