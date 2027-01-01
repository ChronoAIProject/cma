use cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryError;
use cma_sandbox_adapter::provider_capacity_policy::{
    body_chunk_fits, capacity_proof_status_result, declared_body_fits, native_recycle_proof,
    proof_status, required_native_capacity_transport, use_native_capacity_transport, ProofStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_capacity_proof_status(status: u16) {
    let actual = proof_status(status);
    let first = proof_status(200);
    let last = proof_status(299);
    let redirect = proof_status(300);
    let bad_request = proof_status(400);
    let missing = proof_status(404);
    let conflict = proof_status(409);
    let unavailable = proof_status(500);
    let unsupported = proof_status(501);
    assert(((actual is Success) == (200 <= status < 300)) // checks capacity_proof_status_rule with hosted_capacity_proof::check_capacity_proof_status in hosted_capacity_proof::capacity_proof_bounds_and_status_preserve_exact_limits
        && ((actual is Unsupported) == (status == 404 || status == 501))
        && ((actual is IdentityConflict) == (status == 400 || status == 409))
        && first is Success && last is Success && redirect is Unavailable
        && bad_request is IdentityConflict && missing is Unsupported && conflict is IdentityConflict
        && unavailable is Unavailable && unsupported is Unsupported);
}

pub fn check_capacity_proof_declared_body(length: Option<u64>) {
    let actual = declared_body_fits(length);
    let absent = declared_body_fits(None);
    let exact = declared_body_fits(Some(262_144));
    let too_large = declared_body_fits(Some(262_145));
    assert(actual == (match length { Some(n) => n <= 262_144, None => true }) // checks capacity_proof_declared_body_rule with hosted_capacity_proof::check_capacity_proof_declared_body in hosted_capacity_proof::capacity_proof_bounds_and_status_preserve_exact_limits
        && absent && exact && !too_large);
}

pub fn check_capacity_proof_chunk(retained: usize, incoming: usize) {
    let actual = body_chunk_fits(retained, incoming);
    let exact = body_chunk_fits(262_143, 1);
    let empty = body_chunk_fits(262_144, 0);
    let beyond = body_chunk_fits(262_144, 1);
    let large = body_chunk_fits(usize::MAX, 1);
    assert(actual == (incoming == 0 || retained as int + incoming as int <= 262_144) // checks capacity_proof_chunk_rule with hosted_capacity_proof::check_capacity_proof_chunk in hosted_capacity_proof::capacity_proof_bounds_and_status_preserve_exact_limits
        && exact && empty && !beyond && !large);
}


pub fn check_native_recycle_proof(reply: u32, decoded: Result<u16, CapacityRecoveryError>) {
    let ghost decoded_value = decoded;
    let actual = native_recycle_proof(reply, decoded);
    let confirmed = native_recycle_proof(21u32, Ok::<u16, CapacityRecoveryError>(34));
    let malformed = native_recycle_proof(21u32, Err::<u16, CapacityRecoveryError>(CapacityRecoveryError::StateUnconfirmed));
    let ghost exact = match decoded_value {
        Ok(proof) => actual == Ok((reply, proof)),
        Err(error) => actual == Err(error),
    };
    assert(exact && confirmed == Ok((21u32, 34u16)) && malformed == Err(CapacityRecoveryError::StateUnconfirmed)); // checks native_recycle_proof_rule with hosted_capacity_proof::check_native_recycle_proof in hosted_capacity_proof::native_capacity_transport_and_recycle_follow_the_original_evidence
}


pub fn check_capacity_proof_status_result(status: u16) {
    let result = capacity_proof_status_result(proof_status(status));
    let success = capacity_proof_status_result(proof_status(299));
    let unsupported = capacity_proof_status_result(proof_status(501));
    let conflict = capacity_proof_status_result(proof_status(409));
    let unavailable = capacity_proof_status_result(proof_status(500));
    let ghost expected = if 200 <= status < 300 {
        result is Ok
    } else if status == 404 || status == 501 {
        result == Err(CapacityRecoveryError::Unsupported)
    } else if status == 400 || status == 409 {
        result == Err(CapacityRecoveryError::IdentityConflict)
    } else {
        result == Err(CapacityRecoveryError::Unavailable)
    };
    assert(expected && success is Ok // checks capacity_proof_status_result_rule with hosted_capacity_proof::check_capacity_proof_status_result in hosted_capacity_proof::capacity_proof_bounds_and_status_preserve_exact_limits
        && unsupported == Err(CapacityRecoveryError::Unsupported)
        && conflict == Err(CapacityRecoveryError::IdentityConflict)
        && unavailable == Err(CapacityRecoveryError::Unavailable));
}

pub fn check_native_capacity_transport(binding: Option<&u32>) {
    let actual = use_native_capacity_transport(binding);
    let bound = use_native_capacity_transport(Some(&12u32));
    let unbound = use_native_capacity_transport(None::<&u32>);
    assert(actual == (binding is Some) && bound && !unbound); // checks native_capacity_transport_rule with hosted_capacity_proof::check_native_capacity_transport in hosted_capacity_proof::native_capacity_transport_and_recycle_follow_the_original_evidence
}

pub fn required_transport() {
    let present = required_native_capacity_transport(Some(31u64));
    let absent = required_native_capacity_transport(None::<u64>);
    assert(present == Ok(31) && absent == Err(CapacityRecoveryError::Unsupported)); // checks required_native_capacity_transport_rule with hosted_capacity_proof::required_transport in hosted_capacity_recovery::native_driver_refuses_before_dispatch_and_invokes_once
}

}
