//! Exact process-local recovery attachment observation. No authority promotion.
#[cfg(test)]
use super::{InputStatus, LiveAgentRegistry, LiveAgentTarget};

impl LiveAgentRegistry {
    /// A current published connection is an idempotency observation only. The
    /// recovery service must still prove its original receipt and current access.
    // formal: core — Observe the published input and its unfenced watermark in one registry read. | sandbox::live_agents::input_rule::usable_input
    #[cfg(test)]
    pub(crate) fn recovery_attachment_is_active(
        &self,
        target: &LiveAgentTarget,
        authority_fence: u64,
    ) -> bool {
        matches!(
            self.input_status(target, None, Some(authority_fence)),
            InputStatus::Usable
        )
    }
}

#[cfg(test)]
#[path = "capacity_tests.rs"]
mod tests;
