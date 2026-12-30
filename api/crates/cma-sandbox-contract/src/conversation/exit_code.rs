#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("exit_code_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ToolExitCodeKind {
    Execute,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ToolExitCodeFrame {
    ToolCall {
        kind: ToolExitCodeKind,
        raw_exit_code: Option<i64>,
    },
    ToolCallUpdate {
        kind: Option<ToolExitCodeKind>,
        raw_exit_code: Option<i64>,
    },
    Other,
}

// Rule — Return a signed 32-bit exit code only for execute calls and update frames with execute or unspecified kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reported_tool_exit_code_rule(frame, result)))]
pub fn reported_exit_code(frame: ToolExitCodeFrame) -> Option<i32> {
    let raw_code = match frame {
        ToolExitCodeFrame::ToolCall {
            kind: ToolExitCodeKind::Execute,
            raw_exit_code: Some(code),
        } => code,
        ToolExitCodeFrame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(code),
        } => code,
        ToolExitCodeFrame::ToolCallUpdate {
            kind: Some(ToolExitCodeKind::Execute),
            raw_exit_code: Some(code),
        } => code,
        ToolExitCodeFrame::ToolCall { .. } => return None,
        ToolExitCodeFrame::ToolCallUpdate { .. } => return None,
        ToolExitCodeFrame::Other => return None,
    };
    if raw_code < i32::MIN as i64 {
        return None;
    }
    if raw_code > i32::MAX as i64 {
        return None;
    }
    Some(raw_code as i32)
}
