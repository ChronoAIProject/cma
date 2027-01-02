//! Decide which retained operation row a readback may use.

use super::rules::{retained_provider_counters_match, ProviderClaimVersion, ReviveAllocation, StoredCounter};
use crate::sandbox_transactions::pause_source::PauseReplayTarget;
use cma_operation_runner::fenced_timeout::{OperationResource, QuiescenceTarget};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::WorktreeStatus,
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("revive_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedReadGuard {
    Refused,
    BeforeDeadline,
    PhaseOnly,
}

/// Rule — Only the named Sandbox operation is read, and execution also needs its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(guard =>
    ensures retained_read_guard_rule(resource, observed, requested, phase, guard)
))]
pub fn retained_read_guard(
    resource: &OperationResource,
    observed: MajorOpKind,
    requested: MajorOpKind,
    phase: OpExecPhase,
) -> RetainedReadGuard {
    if !matches!(resource, OperationResource::Sandbox) || observed as u8 != requested as u8 {
        return RetainedReadGuard::Refused;
    }
    match phase {
        OpExecPhase::Executing => RetainedReadGuard::BeforeDeadline,
        OpExecPhase::FencingRollback => RetainedReadGuard::PhaseOnly,
    }
}

// Rule — Only an executing Revive on a Sandbox may read the input snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures revive_input_start_rule(resource, kind, phase, read)))]
pub fn revive_input_start_allowed(
    resource: &OperationResource,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> bool {
    matches!(
        retained_read_guard(resource, kind, MajorOpKind::ReviveSandbox, phase),
        RetainedReadGuard::BeforeDeadline
    )
}

/// Rule — The decoded aggregate must have the admitted Revive generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_input_generation_rule(decoded, admitted, accepted)
))]
pub fn revive_input_generation_matches(decoded: u64, admitted: u64) -> bool {
    decoded == admitted
}

/// Rule — A decoded Revive Worktree must be Ready and assigned to the roster Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures revive_worktree_assignment_rule(status, assigned_agent, roster_agent, matches)
))]
pub fn revive_worktree_assignment_matches(
    status: WorktreeStatus,
    assigned_agent: Option<&str>,
    roster_agent: &str,
) -> bool {
    matches!(status, WorktreeStatus::Ready)
        && match assigned_agent {
            Some(agent) => agent == roster_agent,
            None => false,
        }
}

/// The retained source that the pinned target of an operation allows it to read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedTarget<'a> {
    Revive(ReviveAllocation<'a>),
    Pause(PauseReplayTarget<'a>),
}

/// Rule — A Revive reads only for its allocation and a Pause only for its retained runtime. Every other target reads nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retained_target_rule(kind, target, generation, route)))]
pub fn retained_target(
    kind: MajorOpKind,
    target: &QuiescenceTarget,
    generation: u64,
) -> Option<RetainedTarget<'_>> {
    match (kind, target) {
        (
            MajorOpKind::ReviveSandbox,
            QuiescenceTarget::Allocation {
                allocation_id,
                claim,
                controller,
            },
        ) => Some(RetainedTarget::Revive(ReviveAllocation {
            allocation_id: allocation_id.as_str(),
            generation,
            claim: match claim {
                Some(claim) => Some(ProviderClaimVersion {
                    uid: claim.uid.as_str(),
                    resource_version: claim.resource_version.as_str(),
                }),
                None => None,
            },
            controller_uid: match controller {
                Some(controller) => Some(controller.uid.as_str()),
                None => None,
            },
        })),
        (
            MajorOpKind::PauseSandbox,
            QuiescenceTarget::RetainedRuntime {
                runtime_id,
                boot_id,
                home_identity,
            },
        ) => Some(RetainedTarget::Pause(PauseReplayTarget {
            runtime_id: runtime_id.as_str(),
            boot_id: boot_id.as_str(),
            home_identity: home_identity.as_str(),
            generation,
        })),
        _ => None,
    }
}

/// Rule — A row without a readable target, or with another one, is not the row of this operation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires stored matches Some(recorded) ==> (same.requires((recorded, requested))
        && retained_comparison_single_answer(same, (recorded, requested))),
    ensures stored_target_rule(stored, requested, same, matches)
))]
pub fn stored_target_matches<T>(
    stored: Option<T>,
    requested: T,
    same: impl FnOnce(T, T) -> bool,
) -> bool {
    match stored {
        Some(recorded) => same(recorded, requested),
        None => false,
    }
}

// Rule — Require the original attempt and generation before comparing the stored target with the requested one.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires stored matches Some(recorded) ==> (
        retained_row_counters_current(counters, expected)
        ==> (same.requires((recorded, requested))
            && retained_comparison_single_answer(same, (recorded, requested)))),
    ensures retained_row_binding(counters, expected, stored, requested, same, accepted)
))]
pub fn retained_row_matches<T>(
    counters: (StoredCounter, StoredCounter),
    expected: (u32, u64),
    stored: Option<T>,
    requested: T,
    same: impl FnOnce(T, T) -> bool,
) -> bool {
    retained_provider_counters_match(counters.0, counters.1, expected.0, expected.1)
        && stored_target_matches(stored, requested, same)
}

/// Whether the operation still holds the row that it reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedCustody<'a> {
    Held(&'a ActiveOpLease),
    Missing,
    Superseded,
}

/// Rule — The row must still hold an operation. Only a renewal of the admitted lease keeps it.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures retained_custody_rule(current, admitted, custody)))]
pub fn retained_custody<'a>(
    current: Option<&'a ActiveOpLease>,
    admitted: &ActiveOpLease,
) -> RetainedCustody<'a> {
    match current {
        None => RetainedCustody::Missing,
        Some(current) => {
            if current.renews(admitted) {
                RetainedCustody::Held(current)
            } else {
                RetainedCustody::Superseded
            }
        }
    }
}

/// Rule — The expected Sandbox takes the current lease only when that lease renews its own. Otherwise it keeps its own.
#[cfg_attr(verus_keep_ghost, verus_spec(compared => ensures compared_lease_rule(expected, current, compared)))]
pub fn compared_lease<'a>(
    expected: Option<&'a ActiveOpLease>,
    current: Option<&'a ActiveOpLease>,
) -> Option<&'a ActiveOpLease> {
    match (expected, current) {
        (Some(previous), Some(renewal)) => {
            if renewal.renews(previous) {
                Some(renewal)
            } else {
                Some(previous)
            }
        }
        (expected, _) => expected,
    }
}
