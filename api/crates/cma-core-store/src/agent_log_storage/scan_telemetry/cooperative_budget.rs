//! A process-injected time budget for CPU loops, independent of Mongo.
use super::{
    execution_sections::{Clock, ExecutionSections, SectionStats},
    rules::{checkpoint_step, yield_due, CheckpointStep},
};
use std::{
    future::Future,
    time::{Duration, Instant},
};

const SECTION_BUDGET: Duration = Duration::from_millis(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub enabled: bool,
    pub section_budget: Duration,
}
impl Default for Policy {
    // formal: no decision — Keep the pauses off.
    fn default() -> Self {
        Self {
            enabled: false,
            section_budget: SECTION_BUDGET,
        }
    }
}
impl Policy {
    // formal: no decision — Carry the configured choice.
    pub fn enabled(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }
}

pub struct CooperativeBudget<C> {
    execution: ExecutionSections<C>,
    policy: Policy,
    checkpoints: u8,
    yields: u64,
}
impl<C: Clock> CooperativeBudget<C> {
    // formal: no decision — Start with an empty count.
    pub fn new(policy: Policy, clock: C) -> Self {
        Self {
            execution: ExecutionSections::new(clock),
            policy,
            checkpoints: 0,
            yields: 0,
        }
    }
    // formal: core — Pause only an enabled loop whose section used its budget. | Rust clock | Compare whole nanoseconds since the start of the section. | agent_log_storage::scan_telemetry::rules::yield_due
    pub fn should_yield(&self, now: Instant) -> bool {
        let started = self.execution.started_at();
        yield_due(
            self.policy.enabled,
            started.map(|started| now.saturating_duration_since(started).as_nanos()),
            self.policy.section_budget.as_nanos(),
        )
    }
    // formal: no decision — Forward the future to the section observer.
    pub async fn observe<F: Future + Send>(&mut self, future: F, record_poll: bool) -> F::Output {
        self.execution.observe(future, record_poll).await
    }
    // formal: core — Read the clock at every eighth checkpoint of an enabled loop and give way when the section is due. | Tokio scheduler | Count the other checkpoints. | agent_log_storage::scan_telemetry::rules::checkpoint_step
    pub async fn checkpoint(&mut self) {
        match checkpoint_step(self.policy.enabled, self.checkpoints) {
            CheckpointStep::Skip => return,
            CheckpointStep::Count(checkpoints) => {
                self.checkpoints = checkpoints;
                return;
            }
            CheckpointStep::ReadClock => self.checkpoints = 0,
        }
        let now = self.execution.now();
        if self.should_yield(now) {
            self.execution.suspend(now);
            self.yields = self.yields.saturating_add(1);
            tokio::task::yield_now().await;
            self.execution.resume(self.execution.now());
        }
    }
    // formal: core — Return the sections and the pauses. | agent_log_storage::scan_telemetry::rules::replaces_longest
    pub fn finish(&mut self) -> (SectionStats, u64) {
        (self.execution.finish(), self.yields)
    }
}

#[cfg(test)]
#[path = "cooperative_budget_tests.rs"]
mod tests;
