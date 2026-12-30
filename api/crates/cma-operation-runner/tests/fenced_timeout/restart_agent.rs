use std::time::Duration;

use cma_operation_runner::fenced_timeout::restart_agent::restart_provider_result;
use cma_operation_runner::fenced_timeout::restart_agent::restart_timeout_reached;
use cma_operation_runner::fenced_timeout::restart_agent_rules::{
    restart_custody, restart_timer, CustodyLoss, RestartCustodyAction, RestartTimer,
};
use cma_operation_runner::fenced_timeout::restart_agent_rules::{
    RestartFailure, RestartProviderError, RestartProviderNext,
};

#[test]
fn restart_timeout_keeps_submillisecond_precision_and_cutoff_ties() {
    use RestartTimer::*;

    for (remaining_ms, open, expected) in [
        (7, Duration::from_nanos(6_999_999), OpenTimeout),
        (
            7,
            Duration::from_nanos(7_000_000),
            ExecutionCutoff { remaining_ms: 7 },
        ),
        (
            7,
            Duration::from_nanos(7_000_001),
            ExecutionCutoff { remaining_ms: 7 },
        ),
        (0, Duration::ZERO, ExecutionCutoff { remaining_ms: 0 }),
        (
            u64::MAX,
            Duration::MAX,
            ExecutionCutoff {
                remaining_ms: u64::MAX,
            },
        ),
    ] {
        assert_eq!(restart_timer(remaining_ms, open.as_nanos()), expected);
    }
}

#[test]
fn restart_timeout_reads_the_clock_only_for_the_open_timer() {
    let cutoff = 23;
    let tie = restart_timer(7, 7_000_000);
    let reached = restart_timeout_reached(tie, cutoff, || -> Result<i64, &str> {
        panic!("the cutoff timer already reached the deadline")
    });
    assert_eq!(reached, Ok(true));

    let open = restart_timer(7, 6_999_999);
    for (now, expected) in [
        (Ok(22), Ok(false)),
        (Ok(23), Ok(true)),
        (Err("clock"), Err("clock")),
    ] {
        let mut reads = 0;
        let observed = restart_timeout_reached(open, cutoff, || {
            reads += 1;
            now
        });
        assert_eq!(observed, expected);
        assert_eq!(reads, 1);
    }
}

#[test]
fn restart_watch_uses_the_original_cutoff_before_routing_custody_loss() {
    use CustodyLoss::*;
    use RestartCustodyAction::*;

    for (loss, before) in [(Withdrawn, StaleFence), (Expired, Retry)] {
        assert_eq!(restart_custody(loss, 22, 23), before);
        assert_eq!(restart_custody(loss, 23, 23), Rollback);
        assert_eq!(restart_custody(loss, 24, 23), Rollback);
        assert_eq!(restart_custody(loss, i64::MIN, i64::MIN), Rollback);
    }
}

#[test]
fn restart_provider_samples_clock_only_for_other_failures() {
    use RestartProviderError as ReadError;
    use RestartProviderNext as Next;

    for (observed, expected) in [
        (Ok((7, 19)), Next::Continue((7, 19))),
        (Err(ReadError::StaleFence), Next::StaleFence),
        (Err(ReadError::AccessRevoked), Next::Superseded),
    ] {
        let next = restart_provider_result(observed, 20, || -> Result<i64, &str> {
            panic!("this reply must not sample the clock")
        });
        assert_eq!(
            next,
            Ok::<Next<(i32, i32), RestartFailure<&str>>, &str>(expected)
        );
    }
}

#[test]
fn restart_provider_failure_preserves_the_cutoff_and_clock_error() {
    use RestartProviderNext as Next;

    for (clock, expected) in [
        (
            Ok(19),
            Ok(Next::Failure(RestartFailure {
                error: "provider",
                reached_cutoff: false,
            })),
        ),
        (
            Ok(20),
            Ok(Next::Failure(RestartFailure {
                error: "provider",
                reached_cutoff: true,
            })),
        ),
        (
            Ok(21),
            Ok(Next::Failure(RestartFailure {
                error: "provider",
                reached_cutoff: true,
            })),
        ),
        (Err("clock"), Err("clock")),
    ] {
        let mut reads = 0;
        let result = restart_provider_result::<(), _, _>(
            Err(RestartProviderError::Other("provider")),
            20,
            || {
                reads += 1;
                clock
            },
        );
        assert_eq!(result, expected);
        assert_eq!(reads, 1);
    }
}
