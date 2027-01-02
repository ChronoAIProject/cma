//! Compare one selected provider permit before placement.

use super::PhaseBError;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::{RuntimeTransitionAction, RuntimeTransitionPermit};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_replay_rules_spec.rs");

/// Unavailable and Rejected stay the caller's two adapter branches.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayFailure {
    Unavailable,
    Rejected,
}

/// Shared scope failure, including the text the caller already returns.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayScopeError {
    pub failure: ReplayFailure,
    pub text: &'static str,
}

/// Early carries the scope outcome and has no placement value.
/// Authorized carries the stored permit that matched, and only that value may be placed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayGate {
    Early(Result<bool, ReplayScopeError>),
    Authorized(RuntimeTransitionPermit<RuntimeHandle>),
}

/// The carried permit and the placement outcome. Placement is a separate call.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedReplay {
    pub scope: RuntimeTransitionPermit<RuntimeHandle>,
    pub outcome: Result<bool, ReplayScopeError>,
}

// Rule — The stored permit matches only when every field matches, including the action.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures replay_permit_equal_result(stored, presented, result),
))]
pub fn replay_permit_equal(
    stored: &RuntimeTransitionPermit<RuntimeHandle>,
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
) -> bool {
    let runtime = stored.runtime.0 == presented.runtime.0;
    let generation = stored.generation == presented.generation;
    let controller = stored.controller_uid == presented.controller_uid;
    let version = stored.resource_version == presented.resource_version;
    let operation = stored.operation_id == presented.operation_id;
    let action = match stored.action {
        RuntimeTransitionAction::Suspend => {
            matches!(presented.action, RuntimeTransitionAction::Suspend)
        }
        RuntimeTransitionAction::Resume => {
            matches!(presented.action, RuntimeTransitionAction::Resume)
        }
    };
    runtime && generation && controller && version && operation && action
}

// Rule — A present permit is compared. An absent permit is not a match. An error is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_compared_relation(stored, presented, result),
))]
pub fn replay_compared<Delay, Wake>(
    stored: Result<Option<RuntimeTransitionPermit<RuntimeHandle>>, PhaseBError<Delay, Wake>>,
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
) -> Result<bool, PhaseBError<Delay, Wake>> {
    match stored {
        Ok(Some(permit)) => Ok(replay_permit_equal(&permit, presented)),
        Ok(None) => Ok(false),
        Err(error) => Err(error),
    }
}

// Rule — Keep a boolean comparison. Map each scope error to the caller's existing refusal text.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures replay_scope_outcome_relation(compared, result),
))]
pub fn replay_scope_outcome<Delay, Wake>(
    compared: Result<bool, PhaseBError<Delay, Wake>>,
) -> Result<bool, ReplayScopeError> {
    match compared {
        Ok(valid) => Ok(valid),
        Err(PhaseBError::CustodyLost) => Ok(false),
        Err(PhaseBError::RetryAfter(_)) => Err(ReplayScopeError {
            failure: ReplayFailure::Unavailable,
            text: "retained provider scope temporarily unavailable",
        }),
        Err(PhaseBError::RetryNativeHomeAt { .. }) => Err(ReplayScopeError {
            failure: ReplayFailure::Unavailable,
            text: "retained provider scope temporarily unavailable",
        }),
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => Err(ReplayScopeError {
            failure: ReplayFailure::Rejected,
            text: "retained provider scope refused",
        }),
        Err(PhaseBError::RetainedRuntimeUnverified) => Err(ReplayScopeError {
            failure: ReplayFailure::Rejected,
            text: "the original runtime image could not be verified",
        }),
    }
}

// Rule — Placement success becomes acceptance. A placement error stays that error.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures placement_flag_relation(placement, result),
))]
pub fn placement_flag<Delay, Wake>(
    placement: Result<(), PhaseBError<Delay, Wake>>,
) -> Result<bool, PhaseBError<Delay, Wake>> {
    match placement {
        Ok(()) => Ok(true),
        Err(error) => Err(error),
    }
}

// Rule — Compare the caller's already selected read. Return Early, with no placement value, unless every permit field matches. Only the matching stored permit is Authorized.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures replay_gate_result(presented, stored, result),
))]
pub fn replay_gate<Delay, Wake>(
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
    stored: Result<Option<RuntimeTransitionPermit<RuntimeHandle>>, PhaseBError<Delay, Wake>>,
) -> ReplayGate {
    match stored {
        Ok(Some(permit)) => {
            let equal = replay_permit_equal(&permit, presented);
            if equal {
                ReplayGate::Authorized(permit)
            } else {
                let outcome = replay_scope_outcome::<Delay, Wake>(Ok(equal));
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(stored_compared_relation::<Delay, Wake>(Ok(Some(permit)), presented, Ok(equal)));
                    assert(replay_scope_gate_relation::<Delay, Wake>(presented, Ok(Some(permit)), outcome));
                }
                ReplayGate::Early(outcome)
            }
        }
        other => ReplayGate::Early(replay_scope_outcome(replay_compared(other, presented))),
    }
}

// Rule — Apply placement only to the Authorized permit. The caller does not build a placement result before this call.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures place_authorized_scope_result(scope, result.scope, placement, result.outcome),
))]
pub fn place_authorized_scope<Delay, Wake>(
    scope: RuntimeTransitionPermit<RuntimeHandle>,
    placement: Result<(), PhaseBError<Delay, Wake>>,
) -> PlacedReplay {
    PlacedReplay {
        scope,
        outcome: replay_scope_outcome(placement_flag(placement)),
    }
}
