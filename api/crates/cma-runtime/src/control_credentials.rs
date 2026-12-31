//! Admission policy for direct Runtime control credentials.

use crate::decisions::Phase;
use crate::enforcement::{exact_bytes, lower_hex};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_credentials_spec.rs");

/// Accept the lowercase hexadecimal representation of a 256-bit token.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures control_token_format_rule(value@, valid)))]
pub fn control_token_valid(value: &[u8]) -> bool {
    lower_hex(value, 64)
}

/// Only the exact Runtime liveness and readiness paths skip this gate.
#[cfg_attr(verus_keep_ghost, verus_spec(exempt => ensures control_exempt_path_rule(path@, exempt)))]
pub fn control_request_exempt(path: &[u8]) -> bool {
    exact_bytes(path, b"/livez") || exact_bytes(path, b"/ready") || exact_bytes(path, b"/readyz")
}

/// The header iterator supplies its first value and whether a second is present.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures single_control_token_rule(first, repeated, selected)))]
pub fn single_control_token(first: Option<&[u8]>, repeated: bool) -> Option<&[u8]> {
    if repeated {
        return None;
    }
    first
}

/// A regular operation requires that credential delivery has completed.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures runtime_credential_phase_rule(phase, allowed)))]
pub fn runtime_credential_installed(phase: Phase) -> bool {
    matches!(phase, Phase::Credentialed)
}

/// Installed Runtimes can prepare without an owner only if the optional gate was enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unowned_preparation_phase_rule(observed, allowed)))]
pub fn runtime_unowned_preparation(observed: Option<Phase>) -> bool {
    matches!(observed, Some(Phase::Installed))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreparationRequest {
    Resources,
    CacheSkillArchive,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreparationGate {
    Observation,
    Preparation,
    Credentialed,
}

/// Select the admission gate for the operation named by the Runtime request.
#[cfg_attr(verus_keep_ghost, verus_spec(gate => ensures runtime_preparation_gate_rule(request, gate)))]
pub fn runtime_preparation_gate(request: PreparationRequest) -> PreparationGate {
    match request {
        PreparationRequest::Resources => PreparationGate::Observation,
        PreparationRequest::CacheSkillArchive => PreparationGate::Preparation,
        PreparationRequest::Other => PreparationGate::Credentialed,
    }
}
