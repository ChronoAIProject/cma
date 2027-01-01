//! Status and size rules for a provider capacity proof.
use cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_capacity_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PROOF_BYTES: usize = 256 * 1024;

// RFC 9110 §§ 15.3, 15.5.1, 15.5.5, 15.5.10 and 15.6.2.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const FIRST_SUCCESS: u16 = 200;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const LAST_SUCCESS: u16 = 299;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const BAD_REQUEST: u16 = 400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NOT_FOUND: u16 = 404;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CONFLICT: u16 = 409;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NOT_IMPLEMENTED: u16 = 501;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProofStatus {
    Success,
    Unsupported,
    IdentityConflict,
    Unavailable,
}

/// Route each HTTP status to the corresponding proof response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_proof_status_rule(status, result)))]
pub fn proof_status(status: u16) -> ProofStatus {
    match status {
        FIRST_SUCCESS..=LAST_SUCCESS => ProofStatus::Success,
        NOT_FOUND | NOT_IMPLEMENTED => ProofStatus::Unsupported,
        BAD_REQUEST | CONFLICT => ProofStatus::IdentityConflict,
        _ => ProofStatus::Unavailable,
    }
}

/// A present Content-Length must fit the proof buffer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_proof_declared_body_rule(length, result)))]
pub fn declared_body_fits(length: Option<u64>) -> bool {
    match length {
        Some(length) => length <= PROOF_BYTES as u64,
        None => true,
    }
}

/// An append must fit the remaining buffer space.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_proof_chunk_rule(retained, incoming, result)))]
pub fn body_chunk_fits(retained: usize, incoming: usize) -> bool {
    incoming <= PROOF_BYTES.saturating_sub(retained)
}

/// Release the connection for reuse only with its successfully decoded proof.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_recycle_proof_rule(reply, proof, result)))]
pub fn native_recycle_proof<Reply, Proof>(
    reply: Reply,
    proof: Result<Proof, CapacityRecoveryError>,
) -> Result<(Reply, Proof), CapacityRecoveryError> {
    match proof {
        Ok(proof) => Ok((reply, proof)),
        Err(error) => Err(error),
    }
}

/// Preserve the proof response's public error class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_proof_status_result_rule(status, result)))]
pub fn capacity_proof_status_result(status: ProofStatus) -> Result<(), CapacityRecoveryError> {
    match status {
        ProofStatus::Success => Ok(()),
        ProofStatus::Unsupported => Err(CapacityRecoveryError::Unsupported),
        ProofStatus::IdentityConflict => Err(CapacityRecoveryError::IdentityConflict),
        ProofStatus::Unavailable => Err(CapacityRecoveryError::Unavailable),
    }
}

/// Use native transport only when the endpoint supplies a binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_capacity_transport_rule(binding, result)))]
pub fn use_native_capacity_transport<Binding>(binding: Option<&Binding>) -> bool {
    binding.is_some()
}

/// Refuse a missing native producer without admitting any alternative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_native_capacity_transport_rule(transport, result)))]
pub fn required_native_capacity_transport<Transport>(transport: Option<Transport>) -> Result<Transport, CapacityRecoveryError> {
    match transport {
        Some(transport) => Ok(transport),
        None => Err(CapacityRecoveryError::Unsupported),
    }
}
