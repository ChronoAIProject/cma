//! Pure custody rules for an admitted or retained REST operation.

use crate::IdempotencyProblem;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("idempotency_guard_spec.rs");

/// Carry the store and claim only when the operation has been acquired.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IdempotencyGuard<S, C, R> {
    Unkeyed,
    Acquired {
        store: S,
        claim: C,
        replaced_expired: bool,
    },
    Replay(R),
    Fenced(IdempotencyProblem),
}

/// Borrow the original claim of an acquired guard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquired_claim_rule(guard, result)))]
pub fn acquired_claim<S, C, R>(guard: &IdempotencyGuard<S, C, R>) -> Option<&C> {
    match guard {
        IdempotencyGuard::Acquired { claim, .. } => Some(claim),
        _ => None,
    }
}

/// Return the owned store and claim used for durable completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_target_rule(guard, result)))]
pub fn completion_target<S, C, R>(guard: IdempotencyGuard<S, C, R>) -> Option<(S, C)> {
    match guard {
        IdempotencyGuard::Acquired { store, claim, .. } => Some((store, claim)),
        _ => None,
    }
}

/// Generic legacy commands return a fenced refusal without attempting execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_guard_rule(guard, result)))]
pub fn legacy_guard<S, C, R>(
    guard: IdempotencyGuard<S, C, R>,
) -> Result<IdempotencyGuard<S, C, R>, IdempotencyProblem> {
    match guard {
        IdempotencyGuard::Fenced(problem) => Err(problem),
        other => Ok(other),
    }
}

/// A replay or refusal returns its original response before command execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_guard_rule(observed, result)))]
pub fn fresh_guard<S, C, R>(
    observed: Result<IdempotencyGuard<S, C, R>, R>,
) -> Result<IdempotencyGuard<S, C, R>, R> {
    match observed {
        Ok(IdempotencyGuard::Replay(response)) | Err(response) => Err(response),
        Ok(guard) => Ok(guard),
    }
}

/// Borrow the decoded request only when its original decoder succeeded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_body_rule(decoded, result)))]
pub fn decoded_body<T, E>(decoded: &Result<T, E>) -> Option<&T> {
    match decoded {
        Ok(body) => Some(body),
        Err(_) => None,
    }
}

/// Capture a wire digest only for the backed creation collections.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_creation_digest_rule(path, backend_present, result)))]
pub fn capture_creation_digest(path: &str, backend_present: bool) -> bool {
    backend_present && (path == "/api/v1/sandboxes" || path == "/api/v1/agents")
}

/// Classify the parsed, canonical media-type names.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures json_media_type_rule(major, subtype, suffix, result)))]
pub fn json_media_type(major: &str, subtype: &str, suffix: Option<&str>) -> bool {
    if major != "application" {
        return false;
    }
    subtype == "json" || matches!(suffix, Some(name) if name == "json")
}

/// Apply the existing covered-key policy to the original method and route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures covered_key_request_rule(covered, method, path, query_present, backend_present, result)))]
pub fn covered_key_request(
    covered: bool,
    method: &str,
    path: &str,
    query_present: bool,
    backend_present: bool,
) -> bool {
    crate::key_allowed(
        covered,
        method == "POST",
        path == "/api/v1/sandboxes" || path == "/api/v1/agents",
        query_present,
        backend_present,
    )
}
