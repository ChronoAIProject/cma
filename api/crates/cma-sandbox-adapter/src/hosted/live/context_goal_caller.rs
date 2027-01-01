use super::retained_json::JsonFrame;
use cma_sandbox_adapter::hosted_context_goal as state;

pub(super) type ContextGoal = state::ContextGoal<JsonFrame>;
pub(super) type Observation<'a> = state::Observation<'a, JsonFrame>;

impl state::ContextGoalFrame for JsonFrame {
    // formal: no decision — Share the original charged frame through its existing owner.
    fn shared_context_frame(&self) -> Option<Self> {
        self.shared()
    }
}

#[cfg(test)]
use serde_json::Value;
#[cfg(test)]
#[path = "context_goal_tests.rs"]
mod tests;
