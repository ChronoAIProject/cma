use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_canonical_content, ContentAction, ContentCheck, ContentState,
};

use super::super::{AgentOperationError, MAX_AGENT_MESSAGE_BYTES};
use crate::sandbox::task_acceptance::{TaskAcceptanceIntent, TaskAcceptanceIntentPolicy};

pub use cma_conversation_types::sandbox::agent_io::{
    AgentAttachmentReference, AgentContent, AgentInput,
};

pub trait AgentInputPolicy {
    fn canonical(&self) -> Result<AgentInput, AgentOperationError>;
}

impl AgentInputPolicy for AgentInput {
    /// Merge adjacent text items without changing any whitespace or bytes.
    // formal: open — Apply the original ordered content decisions before canonical task validation. | cma_operation_runner::fenced_timeout::turn_rules::turn_canonical_content
    fn canonical(&self) -> Result<Self, AgentOperationError> {
        if turn_canonical_content(ContentCheck::Count(self.content.len())) != ContentAction::Read {
            return Err(invalid("input content count is invalid"));
        }
        let mut content = Vec::new();
        let mut state = ContentState { bytes: 0, meaningful: false, external: false };
        for item in &self.content {
            match item {
                AgentContent::Text { text } => {
                    let bytes = text.len();
                    let follows_text = matches!(content.last(), Some(AgentContent::Text { .. }));
                    let check_text = |meaningful| turn_canonical_content(ContentCheck::Text {
                        state,
                        text_bytes: bytes,
                        meaningful,
                        follows_text,
                        limit: MAX_AGENT_MESSAGE_BYTES,
                    });
                    if check_text(None) != ContentAction::ReadText {
                        return Err(invalid("input is too large"));
                    }
                    match check_text(Some(!text.trim().is_empty())) {
                        ContentAction::Append(next) => {
                            content.push(item.clone());
                            state = next;
                        }
                        ContentAction::Merge(next) => {
                            let Some(AgentContent::Text { text: previous }) = content.last_mut() else {
                                unreachable!("text can merge only with the observed previous text");
                            };
                            previous.push_str(text);
                            state = next;
                        }
                        _ => return Err(invalid("input is too large")),
                    }
                }
                AgentContent::ExternalEvent { context } => {
                    if turn_canonical_content(ContentCheck::Event(state)) != ContentAction::Read {
                        return Err(invalid("only one external event is allowed"));
                    }
                    context.validate()?;
                    let check = ContentCheck::EventBytes {
                        state,
                        reference_bytes: context.runtime_reference().len(),
                    };
                    let ContentAction::Append(next) = turn_canonical_content(check) else {
                        return Err(invalid("input is too large"));
                    };
                    state = next;
                    content.push(item.clone());
                }
                AgentContent::Attachment { reference } => {
                    let check = ContentCheck::Attachment {
                        state,
                        id_ok: valid_label(&reference.id, 256),
                        media_ok: valid_label(&reference.media_type, 128),
                        has_slash: reference.media_type.contains('/'),
                        fingerprint: reference.sha256.as_bytes(),
                        size: reference.size_bytes,
                    };
                    let ContentAction::Append(next) = turn_canonical_content(check) else {
                        return Err(invalid("attachment reference is invalid"));
                    };
                    state = next;
                    content.push(item.clone());
                }
            }
        }
        match turn_canonical_content(ContentCheck::Finish {
            state,
            task: self.task_acceptance.is_some(),
            limit: MAX_AGENT_MESSAGE_BYTES,
        }) {
            ContentAction::ValidateTask => {}
            ContentAction::Empty => return Err(invalid("input must contain content")),
            ContentAction::EventTask => return Err(invalid("task acceptance requires ordinary Agent input")),
            _ => return Err(invalid("input is too large")),
        }
        Ok(Self {
            content,
            task_acceptance: self
                .task_acceptance
                .as_ref()
                .map(TaskAcceptanceIntent::canonical)
                .transpose()?,
        })
    }
}

/// Current runtime dispatch accepts text. Refuse attachments explicitly;
/// silently dropping them would change both the prompt and its fingerprint.
pub(super) fn into_text(input: AgentInput) -> Result<String, AgentOperationError> {
    let canonical = input.canonical()?;
    let mut text = String::new();
    for item in canonical.content {
        match item {
            AgentContent::Text { text: part } => text.push_str(&part),
            AgentContent::ExternalEvent { context } => text.push_str(&context.runtime_reference()),
            AgentContent::Attachment { .. } => return Err(AgentOperationError::ContentUnsupported),
        }
    }
    Ok(text)
}

// formal: open — Validate the original trimmed label and Unicode scalar classes before planning an attachment.
fn valid_label(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

pub(super) fn invalid(detail: &str) -> AgentOperationError {
    AgentOperationError::InvalidRequest(detail.into())
}
