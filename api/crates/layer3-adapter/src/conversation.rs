pub use cma_sandbox_contract::conversation_output::*;

pub fn reported_tool_text(fields: &ToolCallUpdateFields) -> Vec<std::borrow::Cow<'_, str>> {
    if let Some(summary) = crate::codex::deliverable_output::failure_summary(
        fields.status.as_ref(),
        fields.raw_input.as_ref(),
        fields.raw_output.as_ref(),
    ) {
        return vec![summary];
    }
    reported_tool_text_parts(fields.content.as_deref(), fields.raw_output.as_ref())
}

pub fn reported_tool_call_text(call: &ToolCall) -> Vec<std::borrow::Cow<'_, str>> {
    if let Some(summary) = crate::codex::deliverable_output::failure_summary(
        Some(&call.status),
        call.raw_input.as_ref(),
        call.raw_output.as_ref(),
    ) {
        return vec![summary];
    }
    reported_tool_text_parts(Some(&call.content), call.raw_output.as_ref())
}

fn reported_tool_text_parts<'a>(
    content: Option<&'a [ToolCallContent]>,
    raw_output: Option<&'a serde_json::Value>,
) -> Vec<std::borrow::Cow<'a, str>> {
    if let Some(content) = content {
        let diffs = crate::tool_diff::reported_diffs(content).map(std::borrow::Cow::Owned);
        return diffs
            .into_iter()
            .chain(content.iter().filter_map(|item| match item {
                ToolCallContent::Content(block) => match &block.content {
                    ContentBlock::Text(block) => {
                        Some(std::borrow::Cow::Borrowed(block.text.as_str()))
                    }
                    _ => None,
                },
                _ => None,
            }))
            .collect();
    }
    raw_output
        .and_then(|output| output.get("formatted_output"))
        .and_then(serde_json::Value::as_str)
        .into_iter()
        .map(std::borrow::Cow::Borrowed)
        .collect()
}

/// File edits and historical terminal failures can arrive in the initial call.
pub fn has_reported_initial_output(call: &ToolCall) -> bool {
    call.content
        .iter()
        .any(|content| matches!(content, ToolCallContent::Diff(_)))
        || crate::codex::deliverable_output::is_failed_deliverable(
            Some(&call.status),
            call.raw_input.as_ref(),
        )
}

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "deliverable_output_tests.rs"]
mod deliverable_output_tests;
