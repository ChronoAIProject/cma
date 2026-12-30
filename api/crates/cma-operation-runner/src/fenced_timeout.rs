//! Decisions for an effect attempt under a fenced deadline.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fenced_timeout_spec.rs");

/// An effect failure with the caller's relative delay and absolute wake time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PhaseBError<Delay, Wake> {
    RetryAfter(Delay),
    RetryNativeHomeAt {
        ready_at: Wake,
        class: Option<&'static str>,
    },
    Fatal,
    CreateCredentialExpiry,
    RetainedRuntimeUnverified,
    CustodyLost,
}

/// The next action after a timed effect attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PhaseBAction<T, Delay, Wake> {
    Publish(T),
    RetryAfter(Delay),
    RetryNativeHomeAt {
        ready_at: Wake,
        class: Option<&'static str>,
    },
    Deadline,
    EffectRefused,
    CreateCredentialExpiry,
    RetainedRuntimeUnverified,
    Superseded,
}

// Rule — Custody loss supersedes any timed result. Other results can publish or act on the observed failure only inside the budget, otherwise begin deadline rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_b_result(observed, within_budget, result)))]
pub fn phase_b_action<T, Delay, Wake>(
    observed: Option<Result<T, PhaseBError<Delay, Wake>>>,
    within_budget: bool,
) -> PhaseBAction<T, Delay, Wake> {
    match observed {
        Some(Err(PhaseBError::CustodyLost)) => PhaseBAction::Superseded,
        Some(Ok(output)) if within_budget => PhaseBAction::Publish(output),
        Some(Err(error)) if within_budget => match error {
            PhaseBError::RetryAfter(delay) => PhaseBAction::RetryAfter(delay),
            PhaseBError::RetryNativeHomeAt { ready_at, class } => {
                PhaseBAction::RetryNativeHomeAt { ready_at, class }
            }
            PhaseBError::Fatal => PhaseBAction::EffectRefused,
            PhaseBError::CreateCredentialExpiry => PhaseBAction::CreateCredentialExpiry,
            PhaseBError::RetainedRuntimeUnverified => PhaseBAction::RetainedRuntimeUnverified,
            PhaseBError::CustodyLost => PhaseBAction::Superseded,
        },
        _ => PhaseBAction::Deadline,
    }
}

// Rule — Translate a relative or already elapsed wake into wall time, saturate each clock adjustment independently, and never schedule beyond the effect deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_timestamp_result(now_ms, wait_ms, elapsed_ms, deadline_ms, result)))]
pub fn retry_timestamp(now_ms: i64, wait_ms: i64, elapsed_ms: i64, deadline_ms: i64) -> i64 {
    let future = saturate_timestamp(i128::from(now_ms) + i128::from(wait_ms));
    let ready_at_ms = saturate_timestamp(i128::from(future) - i128::from(elapsed_ms));
    if ready_at_ms < deadline_ms {
        ready_at_ms
    } else {
        deadline_ms
    }
}

// Rule — Keep a wall timestamp when it fits and otherwise select the nearest signed storage bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures saturated_timestamp_result(value, result)))]
pub(crate) fn saturate_timestamp(value: i128) -> i64 {
    if value < i128::from(i64::MIN) {
        i64::MIN
    } else if value > i128::from(i64::MAX) {
        i64::MAX
    } else {
        value as i64
    }
}

/// The resource and operation facts that admit a create-only rollback cause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackScope {
    SandboxCreate,
    Other,
}

// Rule — A credential-expiry rollback applies only to Sandbox creation. General rollback causes apply to all admitted operations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_scope_result(create_credential_expiry, scope, result)))]
pub fn rollback_cause_applies(create_credential_expiry: bool, scope: RollbackScope) -> bool {
    !create_credential_expiry || matches!(scope, RollbackScope::SandboxCreate)
}

/// Identity of a rollback action under one exact owner and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackAuthority<'a> {
    pub action_key: &'a str,
    pub runtime_generation: u64,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
}

// Rule — A rollback acknowledgement requires the admitted rollback phase and its exact action, runtime generation, owner and epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_authority_result(expected, observed, result)))]
pub fn rollback_authority_matches(
    expected: Option<RollbackAuthority<'_>>,
    observed: RollbackAuthority<'_>,
) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    observed.action_key == expected.action_key
        && observed.runtime_generation == expected.runtime_generation
        && observed.owner_member == expected.owner_member
        && observed.owner_epoch == expected.owner_epoch
}

/// The allocation and any provider objects named in a rollback target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackAllocation<'a> {
    pub allocation_id: &'a str,
    pub claim: Option<(&'a str, &'a str)>,
    pub controller: Option<(&'a str, &'a str)>,
}

/// The runtime incarnation and its exact Agent slot or durable home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackReceiver<'a> {
    pub runtime_id: &'a str,
    pub boot_id: &'a str,
    pub scope_id: &'a str,
}

/// Observed rollback finality for an already matched authority and target kind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackFinality<'a> {
    Allocation {
        expected: RollbackAllocation<'a>,
        observed: RollbackAllocation<'a>,
        late_requests_fenced: bool,
        inventory_complete: bool,
        surviving_pods: usize,
    },
    AgentSlot {
        expected: RollbackReceiver<'a>,
        observed: RollbackReceiver<'a>,
        old_fence: u64,
        new_fence: u64,
        surviving_processes: usize,
    },
    RetainedRuntime {
        expected: RollbackReceiver<'a>,
        observed: RollbackReceiver<'a>,
        is_sandbox_pause: bool,
        suspend_dispatch_closed: bool,
        original_runtime_ready: bool,
    },
}

// Rule — The optional provider objects must both be absent or name the same nonempty UID and resource version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_object_result(expected, observed, result)))]
fn provider_objects_match(expected: Option<(&str, &str)>, observed: Option<(&str, &str)>) -> bool {
    match (expected, observed) {
        (Some((uid, version)), Some((actual_uid, actual_version))) => {
            !uid.is_empty() && !version.is_empty() && uid == actual_uid && version == actual_version
        }
        (None, None) => true,
        _ => false,
    }
}

// Rule — A target identity must match at all three positions, with every identifier present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_target_result(expected, observed, result)))]
fn rollback_target_matches(expected: RollbackReceiver<'_>, observed: RollbackReceiver<'_>) -> bool {
    !observed.runtime_id.is_empty()
        && !observed.boot_id.is_empty()
        && !observed.scope_id.is_empty()
        && expected.runtime_id == observed.runtime_id
        && expected.boot_id == observed.boot_id
        && expected.scope_id == observed.scope_id
}

// Rule — Rollback can settle only on complete allocation cleanup, a fenced and empty Agent slot, or the ready original Sandbox runtime after closure of suspend dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_finality_result(facts, result)))]
pub fn rollback_target_is_quiescent(facts: RollbackFinality<'_>) -> bool {
    match facts {
        RollbackFinality::Allocation {
            expected,
            observed,
            late_requests_fenced,
            inventory_complete,
            surviving_pods,
        } => {
            late_requests_fenced
                && inventory_complete
                && surviving_pods == 0
                && !expected.allocation_id.is_empty()
                && expected.allocation_id == observed.allocation_id
                && provider_objects_match(expected.claim, observed.claim)
                && provider_objects_match(expected.controller, observed.controller)
        }
        RollbackFinality::AgentSlot {
            expected,
            observed,
            old_fence,
            new_fence,
            surviving_processes,
        } => {
            surviving_processes == 0
                && rollback_target_matches(expected, observed)
                && new_fence > old_fence
        }
        RollbackFinality::RetainedRuntime {
            expected,
            observed,
            is_sandbox_pause,
            suspend_dispatch_closed,
            original_runtime_ready,
        } => {
            suspend_dispatch_closed
                && original_runtime_ready
                && is_sandbox_pause
                && rollback_target_matches(expected, observed)
        }
    }
}
