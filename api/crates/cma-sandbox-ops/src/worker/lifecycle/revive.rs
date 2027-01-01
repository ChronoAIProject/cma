//! Select the original image and build the successor request for Op 7.

use std::time::Duration;

use cma_operation_runner::fenced_timeout::PhaseBError;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::RuntimeAdoptionRequest;

pub use super::revive_rules::{
    admits_successor, predecessor_controller_matches, predecessor_current_boot,
    predecessor_replacement_boot, predecessor_store_refusal, revive_authority_matches,
    select_recorded_image, stopped_predecessor_matches, PredecessorRefusal, PredecessorStoreFault,
    RetainedSource, StoppedPredecessor,
};

// formal: blocked — Carry the original provider request to the successor generation and rebuild its authorized service reaches. | Legacy RuntimeAdoptionRequest, Sandbox credential projection and iterator collection | The original request clone retains image and home. The typed source and successor decision is established before normal Revive dispatch. | worker_lifecycle::revive_successor_preserves_the_original_request
pub fn retained_revive_successor(
    sandbox: &Sandbox,
    source: &RuntimeAdoptionRequest,
    generation: u64,
) -> RuntimeAdoptionRequest {
    let mut successor = source.clone();
    successor.generation = generation;
    successor.spec.reaches = sandbox
        .credential
        .effective_reaches()
        .iter()
        .map(ToString::to_string)
        .collect();
    successor
}

// formal: blocked — Project the actual Store error and convert the selected delay into the original Phase B error. | SandboxStoreError and Duration | predecessor_store_refusal | worker_lifecycle::predecessor_store_errors_keep_their_exact_refusal
pub fn observe_predecessor_store_error(
    error: SandboxStoreError,
) -> PhaseBError<Duration, tokio::time::Instant> {
    let fault = match error {
        SandboxStoreError::Conflict => PredecessorStoreFault::Conflict,
        SandboxStoreError::NotFound => PredecessorStoreFault::NotFound,
        SandboxStoreError::RetainedRuntimeUnverified => {
            PredecessorStoreFault::RetainedRuntimeUnverified
        }
        SandboxStoreError::Unavailable(_) => PredecessorStoreFault::Unavailable,
        _ => PredecessorStoreFault::Other,
    };
    match predecessor_store_refusal(fault) {
        PredecessorRefusal::CustodyLost => PhaseBError::CustodyLost,
        PredecessorRefusal::RetainedRuntimeUnverified => PhaseBError::RetainedRuntimeUnverified,
        PredecessorRefusal::RetrySeconds(seconds) => {
            PhaseBError::RetryAfter(Duration::from_secs(seconds))
        }
        PredecessorRefusal::Fatal => PhaseBError::Fatal,
    }
}
