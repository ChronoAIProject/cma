//! Select the original image and build the successor request for Op 7.

use layer2_core::sandbox::Sandbox;
use layer3_adapter::RuntimeAdoptionRequest;

pub use super::revive_rules::{
    admits_successor, revive_authority_matches, select_recorded_image, stopped_predecessor_matches,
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
