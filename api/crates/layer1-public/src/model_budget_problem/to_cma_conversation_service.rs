//! Definitions that move to `cma-conversation-service`.

use super::*;

pub(crate) fn owner_reset_guidance(reset_at: u64) -> String {
    let reset = layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(reset_at));
    format!(
        "HTTP 402: The owner's model budget is exhausted. The daily window resets at {reset}. Outstanding reservations still count. After budget is available, send a new message to continue. Completed work is preserved and this turn will not replay automatically."
    )
}
