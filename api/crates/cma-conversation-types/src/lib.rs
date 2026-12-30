#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod sandbox;

/// A failure to validate a conversation value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConversationValueError {
    #[error("agent request is invalid: {0}")]
    InvalidRequest(String),
}
