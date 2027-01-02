use cma_conversation_domain::agent_output_index::{supplied_tool, AgentOutputTool, AgentToolOutputState};
use vstd::prelude::*;

verus! {

pub fn check_supplied_tool(call: Option<&str>, tool: Option<&AgentToolOutputState>, original: &AgentToolOutputState) {
    let observed = supplied_tool(call, tool);
    let non_tool = supplied_tool(None, Some(original));
    let absent = supplied_tool(Some("tool"), None);
    let stored = supplied_tool(Some("tool"), Some(original));
    let ghost exact = match (call, tool) {
        (None, _) => observed is None,
        (Some(_), None) => observed is Absent,
        (Some(_), Some(wanted)) => observed matches AgentOutputTool::Stored(actual) && actual == wanted,
    };
    let ghost carried = stored matches AgentOutputTool::Stored(actual) && actual == original;
    assert(exact && non_tool is None && absent is Absent && carried); // checks supplied_tool_rule with tool_observation_client::check_supplied_tool in agent_output_index::only_a_tool_call_supplies_its_original_lookup
}

}
