use super::{cursor, error::Error, shapes::EventItem, AgentV2State};
use layer2_core::sandbox::{AgentEventStreamAuthorization, AgentReplayWindow};

pub(super) const MAX_BYTES: usize = 4 * 1024 * 1024;

pub(super) struct Preferences {
    pub message_bindings: bool,
    pub tool_output: bool,
    pub tool_exit_codes: bool,
    pub retained_output: bool,
    pub external_approval: bool,
}

impl Preferences {
    // formal: no decision — Read the negotiated preferences once and forward each distinct value.
    pub fn from_headers(headers: &axum::http::HeaderMap) -> Self {
        Self {
            message_bindings: message_bindings(headers),
            tool_output: tool_output(headers),
            tool_exit_codes: tool_exit_codes(headers),
            retained_output: retained_output(headers),
            external_approval: preference(headers, super::external_approval::PREFERENCE),
        }
    }
}

// formal: core — Apply the selected evidence reads only to a nonempty authorized window. | replay_rules::approval_binding
pub(super) async fn window(
    state: &AgentV2State,
    authorization: &AgentEventStreamAuthorization,
    after: u64,
    through: Option<u64>,
    limit: u16,
    message_bindings: bool,
) -> Result<AgentReplayWindow, Error> {
    let window = state
        .reads
        .event_stream_window(authorization, after, through, limit)
        .await?;
    // The core read already fenced current authority after checking the tail.
    // With no entries there is no command correlation IO to authorize again.
    // Live and durable frames retain their separate release-time checks.
    let plan = crate::replay_rules::approval_binding(window.entries.len(), message_bindings);
    if plan == crate::replay_rules::ApprovalBinding::Empty {
        return Ok(window);
    }
    let window = state
        .commands
        .bind_replay_window(&state.reads, authorization, window)
        .await?;
    Ok(if plan == crate::replay_rules::ApprovalBinding::Message {
        state
            .commands
            .bind_message_window(&state.reads, authorization, window)
            .await?
    } else {
        window
    })
}

/// Reserve envelope overhead and stop before a row that does not fit. That
/// row retains its own cursor and is the first row fetched by the next page.
// formal: core — Withhold unrequested tool output and stop before the first item beyond the page budget. | replay_rules::approval_payload
pub(super) fn items(
    window: &AgentReplayWindow,
    identity: &str,
    tool_output: bool,
    retained_output: bool,
    tool_exit_codes: bool,
) -> Result<Vec<EventItem>, Error> {
    let mut bytes = 2048;
    let mut result = Vec::new();
    for entry in &window.entries {
        let mut kind = entry.kind.clone();
        use crate::replay_rules::{approval_visibility, ApprovalOutput, ApprovalVisibility};
        use layer2_core::sandbox::agent_io::AgentEventKind;
        let tag = match &kind {
            Some(AgentEventKind::ToolExitCodeReported { .. }) => ApprovalOutput::ExitCode,
            Some(AgentEventKind::ToolOutputReported { .. }) => ApprovalOutput::ToolOutput,
            Some(AgentEventKind::ToolUpdated { .. }) => ApprovalOutput::ToolUpdate,
            _ => ApprovalOutput::Other,
        };
        match approval_visibility(tag, tool_exit_codes, tool_output) {
            ApprovalVisibility::Keep => {}
            ApprovalVisibility::Hide => kind = None,
            ApprovalVisibility::OmitToolContent => {
                if let Some(AgentEventKind::ToolUpdated { output, .. }) = &mut kind {
                    *output = None;
                }
            }
        }
        let item = EventItem {
            retained_output: crate::replay_rules::approval_retained(
                retained_output,
                entry.retained_output,
            )
            .map(Into::into),
            cursor: cursor::event(identity, entry.sequence),
            sequence: entry.sequence,
            appended_at: entry.appended_at.clone(),
            kind,
            response_binding: entry.response_binding.clone().map(Into::into),
            message_command_id: entry.message_command_id.as_ref().map(ToString::to_string),
        };
        let size = serde_json::to_vec(&item).map_err(|_| Error::History)?.len();
        match crate::replay_rules::approval_payload(bytes, size, result.len(), MAX_BYTES) {
            crate::replay_rules::ApprovalPayload::Reject => return Err(Error::History),
            crate::replay_rules::ApprovalPayload::Stop => break,
            crate::replay_rules::ApprovalPayload::Report => bytes += size + 1,
        }
        result.push(item);
    }
    Ok(result)
}

/// An ignored preference preserves old servers and strict old event consumers during rollout.
// formal: no decision — Supply the fixed message bindings token to the shared preference reader.
pub(super) fn message_bindings(headers: &axum::http::HeaderMap) -> bool {
    preference(headers, "cma-message-bindings")
}

// formal: no decision — Supply the fixed live timestamps token to the shared preference reader.
pub(super) fn live_timestamps(headers: &axum::http::HeaderMap) -> bool {
    preference(headers, "cma-live-observed-at")
}

// formal: no decision — Supply the fixed tool output token to the shared preference reader.
pub(super) fn tool_output(headers: &axum::http::HeaderMap) -> bool {
    preference(headers, "cma-tool-output")
}

pub(crate) use crate::tool_exit_codes;

// formal: no decision — Supply the fixed retained output token to the shared preference reader.
pub(super) fn retained_output(headers: &axum::http::HeaderMap) -> bool {
    preference(headers, "cma-retained-output")
}

pub(crate) use crate::request_preferences as preference;
