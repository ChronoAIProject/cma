use cma_sandbox_ops::worker::retry_rules::*;

#[test]
fn cold_home_readiness_preserves_every_adapter_reason() {
    use cma_sandbox_ops::worker::create_retry::cold_home_readiness;
    use layer3_adapter::agent_sandbox::NativeClaimGuardReason as Guard;
    use layer3_adapter::AdapterError;

    for (reason, expected) in [
        (Guard::Pending, ColdHomeReadiness::Pending),
        (Guard::TimedOut, ColdHomeReadiness::Other),
        (Guard::Unschedulable, ColdHomeReadiness::Other),
        (Guard::CrashLoop, ColdHomeReadiness::Other),
        (Guard::ContainerBlocked, ColdHomeReadiness::Other),
        (Guard::Restarting, ColdHomeReadiness::Other),
        (Guard::Inactive, ColdHomeReadiness::Other),
    ] {
        let observed = AdapterError::NativeClaimNotReady(reason);
        let readiness = cold_home_readiness(&observed);
        assert_eq!(readiness, expected, "{reason:?}");
        let wake = cold_home_wake(readiness, Some("plain"), 2_000_000_000);
        if expected == ColdHomeReadiness::Pending {
            assert_eq!(
                wake,
                ColdHomeWake::FromObservation {
                    class: "plain",
                    delay_nanos: 1_000_000_000,
                },
            );
        } else {
            assert_eq!(wake, ColdHomeWake::FromStart);
        }
    }
    assert_eq!(
        cold_home_readiness(&AdapterError::Unavailable("transport".into())),
        ColdHomeReadiness::Other,
    );
}

#[test]
fn cold_home_driver_keeps_the_original_failure_without_a_qualified_home() {
    use cma_operation_runner::fenced_timeout::PhaseBError;
    use cma_sandbox_ops::worker::create_retry::{cold_home_failure, ColdHomeRetry};
    use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
    use layer3_adapter::AdapterError;
    use std::time::Duration;
    use tokio::time::Instant;

    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.lifecycle.home = None;
    let started = Instant::now();
    let retry = ColdHomeRetry {
        attempt: 1,
        enabled: true,
        delay: Duration::from_secs(30),
        started,
    };
    let failure = cold_home_failure(
        &sandbox,
        AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
        retry,
        |observed| {
            assert!(matches!(
                observed,
                AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending)
            ));
            PhaseBError::RetryAfter(Duration::from_millis(250))
        },
    );
    assert_eq!(failure, PhaseBError::RetryAfter(Duration::from_millis(250)));
}

#[test]
fn only_relative_create_retries_can_schedule_a_native_wake() {
    use cma_operation_runner::fenced_timeout::PhaseBError;

    assert!(relative_create_retry(&PhaseBError::<u32, u32>::RetryAfter(
        50
    )));
    assert!(!relative_create_retry(
        &PhaseBError::<u32, u32>::CustodyLost
    ));
    assert!(!relative_create_retry(&PhaseBError::<u32, u32>::Fatal));
    assert!(!relative_create_retry(
        &PhaseBError::<u32, u32>::RetryNativeHomeAt {
            ready_at: 30,
            class: None,
        }
    ));
}

#[test]
fn cold_home_wake_requires_a_qualified_unpublished_home() {
    assert!(cold_home_unpublished(Some(false)));
    assert!(!cold_home_unpublished(Some(true)));
    assert!(!cold_home_unpublished(None));
}

#[test]
fn cold_home_wake_retains_the_configured_base_and_pending_class() {
    assert_eq!(
        cold_home_wake(ColdHomeReadiness::Pending, None, 3_000_000_000),
        ColdHomeWake::FromStart,
    );
    assert_eq!(
        cold_home_wake(ColdHomeReadiness::Other, Some("plain"), 3_000_000_000),
        ColdHomeWake::FromStart,
    );
    for (delay, expected) in [
        (750_000_011, 750_000_011),
        (1_000_000_000, 1_000_000_000),
        (1_000_000_001, 1_000_000_000),
        (u128::MAX, 1_000_000_000),
    ] {
        assert_eq!(
            cold_home_wake(ColdHomeReadiness::Pending, Some("plain"), delay),
            ColdHomeWake::FromObservation {
                class: "plain",
                delay_nanos: expected,
            },
        );
    }
}

#[test]
fn initial_native_home_rule() {
    let mut facts = InitialNativeHome {
        provisioning_execution: true,
        runtime: false,
        suspended: false,
        retirement: false,
        interruption: false,
        home_recovery: false,
        unpublished_recovery: false,
        runtime_update: false,
        runtime_high_water: 1,
        credential_generation: 0,
        credential_delivered: false,
        credential_pending: false,
        credential_current: false,
        retained_native_claim: true,
        native_vct: true,
    };
    assert!(initial_native_home(facts));
    facts.credential_generation = 1;
    assert!(!initial_native_home(facts));
    facts.credential_generation = 0;
    facts.runtime = true;
    assert!(!initial_native_home(facts));
    facts.runtime = false;
    facts.home_recovery = true;
    assert!(!initial_native_home(facts));
    facts.home_recovery = false;
    facts.retained_native_claim = false;
    assert!(!initial_native_home(facts));
}

#[test]
fn initial_native_class_rule() {
    assert_eq!(initial_native_class(true, 4, true, true), Some("machine"));
    assert_eq!(initial_native_class(true, 4, true, false), Some("plain"));
    assert_eq!(initial_native_class(true, 5, true, false), None);
    assert_eq!(initial_native_class(false, 4, true, false), None);
    assert_eq!(initial_native_class(true, 4, false, false), None);
}

#[test]
fn initial_home_recheck_rule() {
    assert!(initial_home_recheck(true, true, true, true));
    assert!(!initial_home_recheck(true, true, false, true));
    assert!(!initial_home_recheck(true, true, true, false));
    assert!(!initial_home_recheck(true, false, true, true));
    assert!(!initial_home_recheck(false, true, true, true));
}
