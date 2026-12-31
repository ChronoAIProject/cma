//! Own the retained observation reservation and the original conversation effect.
use std::sync::{Arc, OnceLock};

use cma_sandbox_adapter::hosted_observation_retention::{observation_weight, retained_observation};
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::ingress_budget::{IngressBudget, IngressReservation};
use crate::{AdapterError, RuntimeOutputUpdate};
#[cfg(test)]
use crate::{ConversationMetadata, ConversationUpdate};

const PROCESS_BYTES: usize = 8 * 1024 * 1024;

// formal: blocked — Get the shared process observation allowance. | Tokio Semaphore and OnceLock | Initialize once with the original capacity and borrow the shared reservation owner. | maximal_metadata_and_usage_match_their_allowance_through_final_clone_drop
pub(super) fn process_pool() -> Arc<Semaphore> {
    static POOL: OnceLock<Arc<Semaphore>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(Semaphore::new(PROCESS_BYTES)))
        .clone()
}

// formal: blocked — Reserve the checked observation weight before any copies. | Ingress reservation and Tokio Semaphore | Call the proved frame and weight routes on the actual observation before reserving the original local and aggregate allowance. | local_and_shared_refusal_copy_no_large_fields_and_rollback_partial_admission
pub(super) fn admit(
    frame: &Value,
    pool: &Arc<Semaphore>,
    aggregate: Option<&IngressBudget>,
) -> crate::Result<Option<RuntimeOutputUpdate>> {
    let Some(fields) = retained_observation(frame) else {
        return Ok(None);
    };
    let weight = observation_weight(&fields, RuntimeOutputUpdate::ACCOUNTED_STORAGE_BYTES)
        .ok_or_else(capacity)?;
    let storage = IngressReservation::try_acquire(pool, aggregate, weight).ok_or_else(capacity)?;
    Ok(Some(RuntimeOutputUpdate::accounted(
        super::acp_observations::into_update(fields.into_owned()),
        storage,
    )))
}

// formal: no decision — Construct the original capacity refusal.
fn capacity() -> AdapterError {
    AdapterError::AtCapacity("runtime observation storage capacity exhausted".into())
}

#[cfg(test)]
#[path = "observation_retention_tests.rs"]
mod tests;
