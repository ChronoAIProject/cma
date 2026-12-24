pub mod sandbox;

/// A failure to validate a conversation value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConversationValueError {
    #[error("agent request is invalid: {0}")]
    InvalidRequest(String),
}
