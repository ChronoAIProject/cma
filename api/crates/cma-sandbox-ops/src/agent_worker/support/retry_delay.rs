//! Keep retry floors and failure budgets attached to the lifecycle status.
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryDecision};
use layer2_core::sandbox::{Agent, AgentStatus};
use std::time::Duration;

use super::WorkerFailure;

// formal: blocked — Legacy retry policy and Duration floor selection retain runtime hold and deletion protection | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn retry_decision(
    agent: &Agent,
    failure: &WorkerFailure,
    base: Duration,
    work_retry_policy_enabled: bool,
) -> WorkRetryDecision {
    let minimum = if failure.is_runtime_hold() {
        removal_delay(base.max(Duration::from_secs(30)), agent.work.attempts)
    } else if agent.status == AgentStatus::Deleting {
        removal_delay(base, agent.work.attempts)
    } else {
        base
    };
    if !work_retry_policy_enabled {
        return WorkRetryDecision {
            delay: minimum,
            parked: false,
        };
    }
    let mut decision = work_retry_policy(
        crate::work_retry::agent_class(agent.status),
        failure.retry_kind,
        agent.work.attempts,
        base,
    );
    // Existing cleanup/runtime hold protection may be slower than an interactive
    // grace period. Enabling this policy must never accelerate those paths.
    decision.delay = decision.delay.max(minimum);
    decision
}

// formal: blocked — Duration arithmetic with bounded shift retains the configured minimum | removal_backoff_keeps_first_retry_and_has_a_five_minute_ceiling
fn removal_delay(base: Duration, attempts: u32) -> Duration {
    // Attempts are durable and reset when the lifecycle advances. A restart or
    // another worker therefore cannot reset the backoff for unchanged work.
    // Keep the first retry unchanged. Never shorten a configured base delay.
    base.saturating_mul(1_u32 << attempts.min(4))
        .min(Duration::from_secs(300).max(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_backoff_keeps_first_retry_and_has_a_five_minute_ceiling() {
        let base = Duration::from_secs(30);
        let delays: Vec<_> = (0..7)
            .map(|attempt| removal_delay(base, attempt).as_secs())
            .collect();
        assert_eq!(delays, [30, 60, 120, 240, 300, 300, 300]);
        assert_eq!(removal_delay(base, u32::MAX), Duration::from_secs(300));
        assert_eq!(
            removal_delay(Duration::from_secs(600), 5),
            Duration::from_secs(600)
        );
    }
}
