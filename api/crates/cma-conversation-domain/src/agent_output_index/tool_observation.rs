//! Supply the tool state available for the original output row.

use super::{AgentOutputTool, AgentToolOutputState};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tool_observation_spec.rs");

/// Rule — Only a tool-call row supplies a tool lookup result, and a stored result preserves the original tool reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures supplied_tool_rule(call, tool, result)
))]
pub fn supplied_tool<'a>(
    call: Option<&str>,
    tool: Option<&'a AgentToolOutputState>,
) -> AgentOutputTool<'a> {
    match (call, tool) {
        (Some(_), Some(tool)) => AgentOutputTool::Stored(tool),
        (Some(_), None) => AgentOutputTool::Absent,
        (None, _) => AgentOutputTool::None,
    }
}
