use crate::lease::{ActiveOpLease, OpExecPhase};
use crate::revive::SandboxReviveCause;
use crate::sandbox_operation::operation_owns_work;
use crate::status::{AgentStatus, SandboxStatus};
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("creation_admission_rules_spec.rs");

/// A child can be reserved only while its Sandbox admits creation work.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures creation_admission_status_rule(status, capture_held, retained, allowed)))]
pub fn creation_admission_allowed(
    status: SandboxStatus,
    capture_held: bool,
    retained: Option<&ActiveOpLease>,
) -> bool {
    !capture_held
        && (matches!(status, SandboxStatus::Active | SandboxStatus::Paused)
            || (matches!(status, SandboxStatus::Reviving)
                && match retained {
                    Some(lease) => {
                        let custody = lease.observe();
                        operation_owns_work(status, custody.kind)
                            && matches!(custody.phase, OpExecPhase::Executing)
                    }
                    None => false,
                }))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreationAdmissionPlan {
    Resume,
    Revive(ActiveOpLease),
    Refresh { revision: u64 },
}

/// Select the mutation for a child admitted under the same Sandbox revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_admission_plan_rule(status, capture_held, retained, cause, supplied, revision, result)))]
pub fn plan_creation_admission(
    status: SandboxStatus,
    capture_held: bool,
    retained: Option<&ActiveOpLease>,
    cause: SandboxReviveCause,
    supplied: Option<ActiveOpLease>,
    revision: u64,
) -> Result<CreationAdmissionPlan, SandboxModelError> {
    if !creation_admission_allowed(status, capture_held, retained)
        || !matches!(
            cause,
            SandboxReviveCause::WorkspaceCreation
                | SandboxReviveCause::AgentCreation
                | SandboxReviveCause::TriggerLaunch
        )
        || (!matches!(status, SandboxStatus::Paused) && supplied.is_some())
    {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.creation_admission",
        });
    }
    match status {
        SandboxStatus::Reviving => Ok(CreationAdmissionPlan::Resume),
        SandboxStatus::Paused => match supplied {
            Some(lease) => Ok(CreationAdmissionPlan::Revive(lease)),
            None => Err(SandboxModelError::InvalidValue {
                field: "sandbox.creation_admission",
            }),
        },
        _ => match revision.checked_add(1) {
            Some(revision) => Ok(CreationAdmissionPlan::Refresh { revision }),
            None => Err(SandboxModelError::InvalidValue {
                field: "sandbox.revision",
            }),
        },
    }
}

/// A retained Home restores only live, already started Agents without a stop request.
#[cfg_attr(verus_keep_ghost, verus_spec(restore => ensures creation_restore_participant_rule(home_retained, status, stop_requested, restore)))]
pub fn creation_restore_participant(
    home_retained: bool,
    status: AgentStatus,
    stop_requested: bool,
) -> bool {
    home_retained && status.is_live() && !matches!(status, AgentStatus::Starting) && !stop_requested
}
