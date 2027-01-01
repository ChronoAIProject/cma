//! Keep retry floors and failure budgets attached to the lifecycle status.
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryDecision};
use layer2_core::sandbox::{Agent, AgentStatus};
use std::time::Duration;

use super::WorkerFailure;

// formal: core — Apply proved retry floor over exact Duration nanoseconds and convert the policy result | retry_rules::apply_retry_floor
pub fn retry_decision(
    agent: &Agent,
    failure: &WorkerFailure,
    base: Duration,
    work_retry_policy_enabled: bool,
) -> WorkRetryDecision {
    let minimum = crate::retry_rules::retry_minimum(
        base.as_nanos(),
        agent.work.attempts,
        failure.is_runtime_hold(),
        agent.status == AgentStatus::Deleting,
    );
    let proposed = work_retry_policy_enabled.then(|| {
        let policy = work_retry_policy(
            crate::work_retry::agent_class(agent.status),
            failure.retry_kind,
            agent.work.attempts,
            base,
        );
        (policy.delay.as_nanos(), policy.parked)
    });
    let (delay, parked) = crate::retry_rules::apply_retry_floor(minimum, proposed);
    WorkRetryDecision {
        delay: duration_from_nanos(delay),
        parked,
    }
}

#[cfg(test)]
fn removal_delay(base: Duration, attempts: u32) -> Duration {
    duration_from_nanos(crate::retry_rules::removal_delay_nanos(
        base.as_nanos(),
        attempts,
    ))
}

// formal: core — Assemble the exact seconds and remainder as a Duration. | retry_rules::retry_duration_parts
fn duration_from_nanos(nanos: u128) -> Duration {
    let (seconds, subsecond) = crate::retry_rules::retry_duration_parts(nanos);
    Duration::new(seconds, subsecond)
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
