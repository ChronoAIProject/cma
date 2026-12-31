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
