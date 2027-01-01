use cma_sandbox_contract::runtime_output_rules::{ack_identity_fits, ack_copy_bytes};
use vstd::prelude::*;

verus! {

pub fn check_ack_identity_fits() {
    let exact = ack_identity_fits(36, 1024, 64);
    assert(exact); // checks ack_identity_fits_rule with runtime_output_rules_client::check_ack_identity_fits in runtime_output_rules::ack_identity_fits_handles_exact_bounds
    let stream = ack_identity_fits(37, 1024, 64);
    assert(!stream);
    let conversation = ack_identity_fits(36, 1025, 64);
    assert(!conversation);
    let payload = ack_identity_fits(36, 1024, 65);
    assert(!payload);
}

pub fn check_ack_copy_bytes() {
    let copies = ack_copy_bytes(8, 7);
    assert(copies == Some(63)); // checks ack_copy_bytes_rule with runtime_output_rules_client::check_ack_copy_bytes in runtime_output_rules::ack_copy_bytes_handles_exact_bounds
    let zero = ack_copy_bytes(usize::MAX, 0);
    assert(zero is None);
    let large = ack_copy_bytes(1, usize::MAX);
    assert(large is None);
}

}
