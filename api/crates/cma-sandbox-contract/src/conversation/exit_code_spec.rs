verus! {

pub open spec fn reported_tool_exit_code_rule(
    frame: ToolExitCodeFrame,
    result: Option<i32>,
) -> bool {
    let eligible_code = match frame {
        ToolExitCodeFrame::ToolCall {
            kind: ToolExitCodeKind::Execute,
            raw_exit_code,
        } => raw_exit_code,
        ToolExitCodeFrame::ToolCallUpdate {
            kind: None,
            raw_exit_code,
        } => raw_exit_code,
        ToolExitCodeFrame::ToolCallUpdate {
            kind: Some(ToolExitCodeKind::Execute),
            raw_exit_code,
        } => raw_exit_code,
        ToolExitCodeFrame::ToolCall { .. } => None,
        ToolExitCodeFrame::ToolCallUpdate { .. } => None,
        ToolExitCodeFrame::Other => None,
    };
    match eligible_code {
        Some(code) => match result {
            Some(actual) => {
                i32::MIN as int <= code as int
                    && code as int <= i32::MAX as int
                    && actual as int == code as int
            }
            None => (code as int) < i32::MIN as int || (code as int) > i32::MAX as int,
        },
        None => result is None,
    }
}

}
