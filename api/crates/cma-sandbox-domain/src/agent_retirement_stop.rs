//! Compare the exact retained Agent and Sandbox custody for retirement stop replay.

use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::status::{AgentStatus, SandboxStatus};
use crate::store::AgentStopReason;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_retirement_stop_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementStopIdentity<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_stop_replay_rule(reason, status, retained_reason, lease, sandbox_status, agent, sandbox, result)))]
pub fn retirement_stop_replays(
    reason: &AgentStopReason,
    status: AgentStatus,
    retained_reason: Option<&AgentStopReason>,
    lease: Option<&ActiveOpLease>,
    sandbox_status: SandboxStatus,
    agent: RetirementStopIdentity<'_>,
    sandbox: RetirementStopIdentity<'_>,
) -> bool {
    if !matches!(reason, AgentStopReason::Owner)
        || !matches!(status, AgentStatus::Stopping)
        || !matches!(retained_reason, Some(AgentStopReason::SandboxRetired))
    {
        return false;
    }
    let Some(held) = lease else {
        return false;
    };
    let observation = held.observe();
    matches!(observation.kind, MajorOpKind::StopAgent)
        && matches!(observation.phase, OpExecPhase::Executing)
        && matches!(sandbox_status, SandboxStatus::Retiring)
        && sandbox.sandbox_id == agent.sandbox_id
        && sandbox.owner == agent.owner
}
