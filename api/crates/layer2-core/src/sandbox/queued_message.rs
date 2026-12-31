pub use cma_sandbox_domain::queued_message::{
    QueuedAgentMessage, QueuedMessageState, MAX_AGENT_MESSAGE_BYTES, MAX_QUEUED_AGENT_MESSAGES,
    QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS,
};

pub(crate) const QUEUED_MESSAGE_RECOVERY_CODE: &str = "dispatch_settlement_missing";
pub(crate) const QUEUED_MESSAGE_RECOVERY_DETAIL: &str =
    "the queued-message write outcome was not settled before the dispatch grace elapsed";
const QUEUED_MESSAGE_ORIGIN_PREFIX: &str = "queued-message:";

// formal: no decision — Render the supplied sequence with the original queue origin prefix.
pub fn queued_message_origin(sequence: u64) -> String {
    format!("{QUEUED_MESSAGE_ORIGIN_PREFIX}{sequence}")
}

pub(super) fn queued_message_origin_sequence(origin: &str) -> Option<u64> {
    origin
        .strip_prefix(QUEUED_MESSAGE_ORIGIN_PREFIX)?
        .parse()
        .ok()
        .filter(|sequence| *sequence > 0)
}
