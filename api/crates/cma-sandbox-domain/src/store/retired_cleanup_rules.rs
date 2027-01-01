use crate::agent_retirement_stop::RetirementStopIdentity;
use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retired_cleanup_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetiredCleanupRefusal {
    AgentState,
    ParentNotFinal,
    HomeNotReleased,
    DebtMismatch,
    PriorStartup,
    QueuedInput,
    LineageMismatch,
    WorktreeState,
}

/// Require the deleting child and its exact authority before checking its parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_cleanup_agent_rule(status, lease, empty_queue, agent, sandbox, result)))]
pub fn check_retired_cleanup_agent(
    status: AgentStatus,
    lease: Option<&ActiveOpLease>,
    empty_queue: bool,
    agent: RetirementStopIdentity<'_>,
    sandbox: RetirementStopIdentity<'_>,
) -> Result<(), RetiredCleanupRefusal> {
    if !matches!(status, AgentStatus::Deleting) {
        return Err(RetiredCleanupRefusal::AgentState);
    }
    let Some(lease) = lease else {
        return Err(RetiredCleanupRefusal::AgentState);
    };
    let retained = lease.observe();
    if !matches!(retained.kind, MajorOpKind::DeleteAgent)
        || !matches!(retained.phase, OpExecPhase::Executing)
    {
        return Err(RetiredCleanupRefusal::AgentState);
    }
    if !empty_queue {
        return Err(RetiredCleanupRefusal::QueuedInput);
    }
    if agent.sandbox_id != sandbox.sandbox_id || agent.owner != sandbox.owner {
        return Err(RetiredCleanupRefusal::LineageMismatch);
    }
    Ok(())
}

/// Observe whether the stored parent has reached the terminal retirement shape.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_cleanup_parent_rule(status, retirement_stamp, bound, suspended, provisioning, lease, result)))]
pub fn retired_cleanup_parent_observation(
    status: SandboxStatus,
    retirement_stamp: bool,
    bound: bool,
    suspended: bool,
    provisioning: bool,
    lease: Option<&ActiveOpLease>,
) -> bool {
    matches!(status, SandboxStatus::Retired)
        && retirement_stamp
        && !bound
        && !suspended
        && !provisioning
        && match lease {
            Some(lease) => matches!(lease.observe().kind, MajorOpKind::RetireSandbox),
            None => true,
        }
}
