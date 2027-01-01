use cma_sandbox_adapter::{hosted_capture_offer, update_capture_policy::*};
use vstd::prelude::*;

verus! {
pub fn check_hosted_capture_offer() {
    let mut slot = None;
    let admitted = hosted_capture_offer(&mut slot, 7u64);
    let retained = slot;
    let excess = hosted_capture_offer(&mut slot, 19u64);
    assert(admitted == Ok(()) && retained == Some(7) && excess == Err(19) && slot == Some(7)); // checks hosted_capture_offer_rule with check_hosted_capture_offer in update_capture::one_frame_retains_first_update
}

pub fn check_hosted_capture_read() {
    let first = hosted_capture_read_allowed(false);
    let overflow = hosted_capture_read_allowed(true);
    assert(first && !overflow); // checks hosted_capture_read_rule with check_hosted_capture_read in update_capture::capture_overflow_and_relay_mode_preserve_original_boundaries
}

pub fn check_hosted_relay_bounded() {
    let admitted = hosted_relay_bounded(RelayMode::Admitted);
    let capture = hosted_relay_bounded(RelayMode::Capture);
    assert(admitted && !capture); // checks hosted_relay_bounded_rule with check_hosted_relay_bounded in update_capture::capture_overflow_and_relay_mode_preserve_original_boundaries
}

pub fn check_hosted_relay_entry() {
    let ordinary = hosted_relay_entry_observed(RelayMode::Bounded);
    let legacy_capture = hosted_relay_entry_observed(RelayMode::LegacyCapture);
    let capture = hosted_relay_entry_observed(RelayMode::Capture);
    assert(ordinary && !legacy_capture && !capture); // checks hosted_relay_entry_rule with check_hosted_relay_entry in update_capture::capture_overflow_and_relay_mode_preserve_original_boundaries
}
}
