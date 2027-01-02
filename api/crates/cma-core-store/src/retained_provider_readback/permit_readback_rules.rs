//! Decisions over the original inputs to retained provider readback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("permit_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORKSPACE_RUNTIME_STOP: &str = "op_workspace_runtime_stop_v1";

// Rule — A forward permit requires the original controller UID; a missing authority returns the caller's conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures forward_controller_required(controller, conflict, result)
))]
pub fn require_forward_controller<'a, E>(
    controller: Option<&'a str>,
    conflict: E,
) -> Result<&'a str, E> {
    match controller {
        Some(uid) => Ok(uid),
        None => Err(conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceStopCommitFilter<'a, H, V> {
    PermitField {
        held: H,
        field: &'a str,
        permit: &'a V,
    },
    LiteralPair {
        held: H,
        permit: (&'a str, &'a V),
        stop: (&'static str, &'a V),
    },
}

// Rule — Keep the original held predicate and choose field insertion or both ordered literal equalities.
#[cfg_attr(verus_keep_ghost, verus_spec(filter =>
    ensures workspace_stop_commit_filter_rule(held, field, permit, stop, filter)
))]
pub fn workspace_stop_commit_terms<'a, H, V>(
    held: H,
    field: &'a str,
    permit: &'a V,
    stop: Option<&'a V>,
) -> WorkspaceStopCommitFilter<'a, H, V> {
    match stop {
        None => WorkspaceStopCommitFilter::PermitField {
            held,
            field,
            permit,
        },
        Some(stop) => WorkspaceStopCommitFilter::LiteralPair {
            held,
            permit: (field, permit),
            stop: (WORKSPACE_RUNTIME_STOP, stop),
        },
    }
}

// Rule — Only a successfully decoded retained target proceeds to counters and custody.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    ensures decoded_retained_target_rule(decoded, target)
))]
pub fn decoded_retained_target<T, E>(decoded: Option<Result<T, E>>) -> Option<T> {
    match decoded {
        Some(Ok(target)) => Some(target),
        None | Some(Err(_)) => None,
    }
}
