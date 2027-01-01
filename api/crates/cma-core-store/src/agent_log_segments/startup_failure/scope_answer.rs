//! Ask once whether the operation is still current, and only where an answer depends on it.

pub mod rules;

use rules::chosen;
pub use rules::ScopeAnswer;

impl<T> ScopeAnswer<T> {
    // formal: core — Ask for the operation at most once, after everything else is decided. | Ownership and shard readers, which may publish what they see | A final answer never asks. | agent_log_segments::startup_failure::scope_answer::rules::chosen
    pub fn settle(self, is_current: impl FnOnce() -> bool) -> T {
        match self {
            Self::Final(answer) => answer,
            Self::IfCurrent { current, lapsed } => chosen(current, lapsed, is_current()),
        }
    }
}
