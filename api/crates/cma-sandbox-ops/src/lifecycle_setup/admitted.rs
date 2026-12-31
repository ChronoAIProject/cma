//! Preserve the admitted first message and the historical setup fallback.

use crate::lifecycle_setup_rules::{admitted_first_message_source, FirstMessage, SetupBehavior};

// formal: blocked — Copy the selected persisted message or invoke the caller's legacy repository codec only for the proved fallback. | lifecycle_setup::admitted_setup_preserves_source_bytes_and_lazy_fallback
pub fn admitted_first_message(
    initial: Option<&str>,
    captured: Option<&str>,
    behavior: SetupBehavior,
    repository_json: impl FnOnce() -> Option<String>,
) -> Option<String> {
    match admitted_first_message_source(initial, captured, behavior) {
        FirstMessage::Recorded(message) => Some(message.into()),
        FirstMessage::LegacyBuilder => Some(super::first_message(repository_json().as_deref())),
        FirstMessage::None => None,
    }
}
