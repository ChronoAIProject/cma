//! Validate one complete provider inventory before adoption.
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::RuntimeObservation;
use std::collections::BTreeSet;

// formal: blocked — Keep Wire strings, control characters and both unique indexes. | BTreeSet and Unicode | Reject invalid_handle and duplicate handles or sandbox generations before adoption. | hosted_inventory::ambiguous_inventory_is_refused
pub fn valid_inventory(inventory: &[RuntimeObservation<RuntimeHandle>]) -> bool {
    let mut handles = BTreeSet::new();
    let mut generations = BTreeSet::new();
    for observation in inventory {
        if invalid_handle(&observation.handle)
            || observation.sandbox_id.trim().is_empty()
            || observation.sandbox_id.trim() != observation.sandbox_id
            || observation.sandbox_id.len() > 256
            || observation.sandbox_id.chars().any(char::is_control)
            || observation.generation == 0
            || !sha256_fingerprint(&observation.image_sha256)
            || observation.spec_fingerprint.len() != 43
            || !observation
                .spec_fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || observation.runtime_contract.trim().is_empty()
            || observation.runtime_contract.trim() != observation.runtime_contract
            || observation.runtime_contract.len() > 64
            || observation.runtime_contract.chars().any(char::is_control)
            || observation.lifecycle.state.trim().is_empty()
            || observation.lifecycle.state.len() > 128
            || observation.lifecycle.state.chars().any(char::is_control)
            || observation.lifecycle.reason.as_ref().is_some_and(|reason| {
                reason.chars().count() > 1_024
                    || reason.chars().any(|character| {
                        character.is_control() && !matches!(character, '\n' | '\t')
                    })
            })
            || !handles.insert(observation.handle.clone())
            || !generations.insert((observation.sandbox_id.clone(), observation.generation))
        {
            return false;
        }
    }
    true
}

// formal: blocked — Validate the exact handle before a lookup. | Unicode trimming and control tables | No surrounding space or control and at most 512 bytes. | hosted_inventory::ambiguous_inventory_is_refused
pub fn invalid_handle(handle: &RuntimeHandle) -> bool {
    handle.0.trim().is_empty()
        || handle.0.trim() != handle.0
        || handle.0.len() > 512
        || handle.0.chars().any(char::is_control)
}

// formal: blocked — Inspect the original ASCII spelling. | byte iterator | Check both Wire fingerprints against the same URL alphabet and byte count. | hosted_inventory::ambiguous_inventory_is_refused
fn sha256_fingerprint(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
