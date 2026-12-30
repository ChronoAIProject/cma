use std::cell::Cell;
use std::future::Future;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use cma_operation_runner::fenced_timeout::restart_agent::{
    follow_restart_activation, release_restart_ready, restart_provider_result,
    restart_timeout_reached, ReleasedRestart,
};
use cma_operation_runner::fenced_timeout::restart_agent_rules::{
    restart_custody, restart_generation, restart_ready_action, restart_runtime_matches,
    restart_timer, CustodyLoss, RestartCustodyAction, RestartFailure, RestartProviderError,
    RestartProviderNext, RestartReadyAction, RestartReadyWrite, RestartRuntime, RestartTimer,
    RestartUnpublished,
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

#[test]
fn restart_generation_requires_an_existing_successor() {
    assert_eq!(restart_generation(None), None);
    assert_eq!(restart_generation(Some(0)), Some(1));
    assert_eq!(restart_generation(Some(9)), Some(10));
    assert_eq!(restart_generation(Some(u64::MAX - 1)), Some(u64::MAX));
    assert_eq!(restart_generation(Some(u64::MAX)), None);
}

#[test]
fn restart_superseded_releases_before_sampling_the_cutoff() {
    use ReleasedRestart as After;
    use RestartReadyWrite as Write;

    assert_eq!(
        restart_ready_action::<&str>(Ok(Write::Applied)),
        RestartReadyAction::Activate,
    );
    for (observed, expected) in [
        (Ok(Write::StaleFence), Ok(After::StaleFence)),
        (Err("store"), Err("store")),
    ] {
        let RestartReadyAction::Release(pending) = restart_ready_action(observed) else {
            panic!("an unpublished write must release staging");
        };
        let released = Cell::new(false);
        let result = release_restart_ready(
            pending,
            23,
            || assert!(!released.replace(true)),
            || -> Result<i64, &str> { panic!("must not sample the clock") },
        );
        assert_eq!(result, expected);
        assert!(released.get());
    }
    for (clock, expected) in [
        (Ok(22), Ok(After::Superseded)),
        (Ok(23), Ok(After::RollbackAtCutoff)),
        (Ok(24), Ok(After::RollbackAtCutoff)),
        (Err("clock"), Err("clock")),
    ] {
        let RestartReadyAction::Release(pending @ RestartUnpublished::Superseded) =
            restart_ready_action::<&str>(Ok(Write::Superseded))
        else {
            panic!("supersession must release before reading the clock");
        };
        let step = Cell::new(0);
        let result = release_restart_ready(
            pending,
            23,
            || assert_eq!(step.replace(1), 0),
            || {
                assert_eq!(step.replace(2), 1);
                clock
            },
        );
        assert_eq!(result, expected);
        assert_eq!(step.get(), 2);
    }
}

#[test]
fn restart_activation_runs_only_its_selected_followup() {
    for (activated, expected) in [(Ok(()), "choices"), (Err("registry"), "recover")] {
        let observed = Cell::new(None);
        let mut effect = std::pin::pin!(follow_restart_activation(
            activated,
            || async { assert_eq!(observed.replace(Some("recover")), None) },
            || async { assert_eq!(observed.replace(Some("choices")), None) },
        ));
        let waker = Waker::noop();
        assert_eq!(
            effect.as_mut().poll(&mut Context::from_waker(waker)),
            Poll::Ready(())
        );
        assert_eq!(observed.get(), Some(expected));
    }
}

#[test]
fn restart_requires_every_retained_runtime_coordinate() {
    let retained = RestartRuntime {
        sandbox: "sandbox",
        generation: 7,
        home: "home",
        boot: "boot",
    };
    assert!(restart_runtime_matches(retained, Some(retained)));
    assert!(!restart_runtime_matches(retained, None));
    for changed in [
        RestartRuntime {
            sandbox: "another",
            ..retained
        },
        RestartRuntime {
            generation: 8,
            ..retained
        },
        RestartRuntime {
            home: "another",
            ..retained
        },
        RestartRuntime {
            boot: "another",
            ..retained
        },
    ] {
        assert!(!restart_runtime_matches(retained, Some(changed)));
    }
}
