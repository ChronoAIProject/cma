//! Original Agent Open operation, conversation and runtime generation.

use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_tool_open_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_initial_rule(incarnation, status, operation, valid)))]
pub fn tool_open_initial(incarnation: Option<u64>, status: AgentStatus, operation: Option<MajorOpKind>) -> bool {
    incarnation == Some(1)
        && !matches!(status, AgentStatus::Restarting)
        && !matches!(operation, Some(MajorOpKind::RestartAgent))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_conversation_rule(requested, observed, valid)))]
pub fn tool_open_conversation(requested: Option<&str>, observed: Option<&str>) -> bool {
    match requested {
        None => true,
        Some(requested) => matches!(observed, Some(value) if value == requested),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_generation_rule(agent, sandbox, valid)))]
pub fn tool_open_generation(agent: Option<u64>, sandbox: Option<u64>) -> bool {
    agent.is_some() && agent == sandbox
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolOpenRead {
    Pending,
    Published,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures tool_open_read_rule(status, route)))]
pub fn tool_open_read(status: AgentStatus) -> ToolOpenRead {
    match status {
        AgentStatus::Starting | AgentStatus::Restarting => ToolOpenRead::Pending,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval => {
            ToolOpenRead::Published
        }
        _ => ToolOpenRead::Absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_published_row_rule(status, reuse_cleanup, history_seal, valid)))]
pub fn tool_open_published_row(status: AgentStatus, reuse_cleanup: bool, history_seal: bool) -> bool {
    matches!(tool_open_read(status), ToolOpenRead::Published) && !reuse_cleanup && !history_seal
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenSettlement<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<u64>,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_settlement_rule(settled, operation, fence, revision, valid)))]
pub fn tool_open_settlement(
    settled: OpenSettlement<'_>,
    operation: &str,
    fence: u64,
    revision: u64,
) -> bool {
    matches!(settled.operation, Some(observed) if observed == operation)
        && settled.fence == Some(fence)
        && matches!(settled.generation, Some(observed) if observed <= revision)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_workspace_rule(retained, observed, valid)))]
pub fn tool_open_workspace(retained: Option<&str>, observed: Option<&str>) -> bool {
    match (retained, observed) {
        (Some(retained), Some(observed)) => retained == observed,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_origin_rule(origin, write, valid)))]
pub fn tool_open_origin(origin: u64, write: u64) -> bool {
    origin > 0 && origin <= write
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RestartOpenReply<'a> {
    pub fence: u64,
    pub effect: &'a str,
    pub agent: &'a str,
    pub conversation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_restart_reply_rule(observed, expected, valid)))]
pub fn tool_open_restart_reply(
    observed: RestartOpenReply<'_>,
    expected: RestartOpenReply<'_>,
) -> bool {
    observed.fence == expected.fence
        && observed.effect == expected.effect
        && observed.agent == expected.agent
        && match (observed.conversation, expected.conversation) {
            (Some(observed), Some(expected)) => observed == expected,
            _ => false,
        }
}
