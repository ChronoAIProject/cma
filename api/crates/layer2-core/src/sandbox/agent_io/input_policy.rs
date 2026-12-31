use super::super::{AgentOperationError, MAX_AGENT_MESSAGE_BYTES};
use crate::sandbox::task_acceptance::{TaskAcceptanceIntent, TaskAcceptanceIntentPolicy};

pub use cma_conversation_types::sandbox::agent_io::{AgentAttachmentReference, AgentContent, AgentInput};

const MAX_CONTENT_ITEMS: usize = 32;

pub trait AgentInputPolicy {
    fn canonical(&self) -> Result<AgentInput, AgentOperationError>;
}

impl AgentInputPolicy for AgentInput {
    /// Merge adjacent text items without changing any whitespace or bytes.
    fn canonical(&self) -> Result<Self, AgentOperationError> {
        if self.content.is_empty() || self.content.len() > MAX_CONTENT_ITEMS {
            return Err(invalid("input content count is invalid"));
        }
        let mut content = Vec::new();
        let mut bytes = 0usize;
        let mut meaningful = false;
        let mut external = false;
        for item in &self.content {
            match item {
                AgentContent::Text { text } => {
                    bytes = bytes
                        .checked_add(text.len())
                        .ok_or_else(|| invalid("input is too large"))?;
                    if bytes > MAX_AGENT_MESSAGE_BYTES {
                        return Err(invalid("input is too large"));
                    }
                    meaningful |= !text.trim().is_empty();
                    if let Some(AgentContent::Text { text: previous }) = content.last_mut() {
                        previous.push_str(text);
                    } else {
                        content.push(item.clone());
                    }
                }
                AgentContent::ExternalEvent { context } => {
                    if external {
                        return Err(invalid("only one external event is allowed"));
                    }
                    external = true;
                    context.validate()?;
                    bytes += context.runtime_reference().len();
                    content.push(item.clone());
                }
                AgentContent::Attachment { reference } => {
                    if !valid_label(&reference.id, 256)
                        || !valid_label(&reference.media_type, 128)
                        || !reference.media_type.contains('/')
                        || reference.sha256.len() != 64
                        || !reference
                            .sha256
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        || reference.size_bytes == 0
                    {
                        return Err(invalid("attachment reference is invalid"));
                    }
                    meaningful = true;
                    content.push(item.clone());
                }
            }
        }
        if bytes > MAX_AGENT_MESSAGE_BYTES {
            return Err(invalid("input is too large"));
        }
        if !meaningful {
            return Err(invalid("input must contain content"));
        }
        if external && self.task_acceptance.is_some() {
            return Err(invalid("task acceptance requires ordinary Agent input"));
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
            AgentContent::ExternalEvent { context } => {
                text.push_str(&context.runtime_reference())
            }
            AgentContent::Attachment { .. } => {
                return Err(AgentOperationError::ContentUnsupported)
            }
        }
    }
    Ok(text)
}

fn valid_label(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

pub(super) fn invalid(detail: &str) -> AgentOperationError {
    AgentOperationError::InvalidRequest(detail.into())
}
