//! Retained input edits on the immutable command received by a Turn worker.

use crate::queued_input_rules::{
    permits_queued_edit, QueuedInput, QueuedInputCommand, QueuedInputStatus,
};
use cma_conversation_types::sandbox::agent_io::{AgentCommand, AgentContent, AgentResponseStatus};
use cma_types::ids::AgentCommandId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_queued_input_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedEdit<'a> {
    pub schema_version: u16,
    pub command_id: &'a AgentCommandId,
    pub command_revision: u64,
    pub text: &'a str,
}

// Rule — Keep the exact command variant when projecting the recorded input.
#[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures queued_command_tag_rule(command, tag)))]
pub fn queued_command_tag<C, M>(command: &AgentCommand<C, M>) -> QueuedInputCommand {
    match command {
        AgentCommand::Message { .. } => QueuedInputCommand::Message,
        AgentCommand::Steer { .. } => QueuedInputCommand::Steer,
        AgentCommand::Interrupt => QueuedInputCommand::Interrupt,
        AgentCommand::AnswerApproval { .. } => QueuedInputCommand::AnswerApproval,
    }
}

// Rule — Keep the exact stored response status even after a later claim.
#[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures queued_status_tag_rule(status, tag)))]
pub fn queued_status_tag(status: AgentResponseStatus) -> QueuedInputStatus {
    match status {
        AgentResponseStatus::Queued => QueuedInputStatus::Queued,
        AgentResponseStatus::InProgress => QueuedInputStatus::InProgress,
        AgentResponseStatus::WaitingAction => QueuedInputStatus::WaitingAction,
        AgentResponseStatus::Completed => QueuedInputStatus::Completed,
        AgentResponseStatus::Failed => QueuedInputStatus::Failed,
        AgentResponseStatus::Cancelled => QueuedInputStatus::Cancelled,
    }
}

// Rule — Check the retained edit before reading its actor or canonicalizing its exact text.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires retained_edit_answers(edit, source_id, source_revision, facts, canonical),
    ensures retained_edit_rule(edit, source_id, source_revision, facts, canonical, result)
))]
pub fn validate_retained_edit<'a, T>(
    edit: RetainedEdit<'a>,
    source_id: &AgentCommandId,
    source_revision: u64,
    facts: impl FnOnce() -> QueuedInput<'a>,
    canonical: impl FnOnce(&'a str) -> Result<T, ()>,
) -> Result<T, ()> {
    if edit.schema_version != 1
        || edit.command_id.as_str() != source_id.as_str()
        || edit.command_revision < 2
        || edit.command_revision > source_revision
        || !permits_queued_edit(facts())
    {
        return Err(());
    }
    canonical(edit.text)
}

// Rule — Preserve an unedited command or replace only the content of a validated Message.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires edit matches Some(change) ==> {
        &&& retained_edit_answers(change, source_id, source_revision, facts, canonical)
        &&& retained_message_content(change, source_id, source_revision, facts, canonical)
    },
    ensures effective_queued_command_rule(&command, edit, source_id, source_revision, facts, canonical, result)
))]
pub fn effective_queued_command<'a, C, M>(
    command: AgentCommand<C, M>,
    edit: Option<RetainedEdit<'a>>,
    source_id: &AgentCommandId,
    source_revision: u64,
    facts: impl FnOnce() -> QueuedInput<'a>,
    canonical: impl FnOnce(&'a str) -> Result<Vec<AgentContent<C>>, ()>,
) -> Result<AgentCommand<C, M>, ()> {
    let Some(edit) = edit else {
        return Ok(command);
    };
    let content = validate_retained_edit(edit, source_id, source_revision, facts, canonical)?;
    let AgentCommand::Message { mut input, order, metadata } = command else {
        return Err(());
    };
    input.content = content;
    Ok(AgentCommand::Message { input, order, metadata })
}
