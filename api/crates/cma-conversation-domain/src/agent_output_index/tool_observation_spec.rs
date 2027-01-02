verus! {

pub open spec fn supplied_tool_rule(
    call: Option<&str>,
    tool: Option<&AgentToolOutputState>,
    result: AgentOutputTool<'_>,
) -> bool {
    match (call, tool) {
        (None, _) => result is None,
        (Some(_), None) => result is Absent,
        (Some(_), Some(expected)) => result matches AgentOutputTool::Stored(actual) && actual == expected,
    }
}

}
