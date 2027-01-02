verus! {

pub open spec fn supplied_tool_rule(
    call: Option<&str>,
    tool: Option<&AgentToolOutputState>,
    result: AgentOutputTool<'_>,
) -> bool {
    &&& (result is None) == (call is None)
    &&& (result is Absent) == (call is Some && tool is None)
    &&& (result is Stored) ==> (call is Some && tool == Some(result->0))
}

}
