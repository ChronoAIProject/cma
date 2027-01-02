use cma_operation_runner::fenced_timeout::agent_retry_policy_rules::*;
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn keeps_the_first_delay_and_caps_with_the_configured_floor() {
    let base = 30 * RETRY_SECOND_NS;
    let delays: Vec<_> = (0..7)
        .map(|attempt| work_retry_backoff(base, attempt) / RETRY_SECOND_NS)
        .collect();
    assert_eq!(delays, [30, 60, 120, 240, 300, 300, 300]);
    assert_eq!(
        work_retry_backoff(600 * RETRY_SECOND_NS, u32::MAX),
        600 * RETRY_SECOND_NS
    );
    assert_eq!(work_retry_backoff(u128::MAX, 4), u128::MAX);
}

#[test]
fn parks_maintenance_at_exact_external_and_ordinary_budgets() {
    let base = RETRY_SECOND_NS;
    assert!(!work_retry_pacing(true, true, 2, base).parked);
    assert_eq!(
        work_retry_pacing(true, true, 3, base),
        WorkRetryPacing {
            delay_ns: RETRY_PROBE_NS,
            parked: true
        }
    );
    assert!(!work_retry_pacing(true, false, 11, base).parked);
    assert!(work_retry_pacing(true, false, 12, base).parked);
    assert_eq!(
        work_retry_pacing(false, true, 2, base),
        WorkRetryPacing {
            delay_ns: base,
            parked: false
        }
    );
    assert!(!work_retry_pacing(false, true, u32::MAX, base).parked);
}

#[test]
fn keeps_runtime_and_delete_floors_with_both_policy_settings() {
    let base = RETRY_SECOND_NS;
    let labels = ["ledger", "startup"];
    let hold = agent_retry_pacing(AgentStatus::Ready, "ledger", labels, false, true, 3, base);
    assert_eq!(
        hold,
        WorkRetryPacing {
            delay_ns: 240 * base,
            parked: false
        }
    );
    let deleting = agent_retry_pacing(
        AgentStatus::Deleting,
        "ordinary",
        labels,
        false,
        false,
        3,
        base,
    );
    assert_eq!(
        deleting,
        WorkRetryPacing {
            delay_ns: 8 * base,
            parked: false
        }
    );
    let stopping = agent_retry_pacing(
        AgentStatus::Stopping,
        "ordinary",
        labels,
        false,
        false,
        3,
        base,
    );
    assert_eq!(
        stopping,
        WorkRetryPacing {
            delay_ns: base,
            parked: false
        }
    );
    let parked = agent_retry_pacing(
        AgentStatus::Deleting,
        "ordinary",
        labels,
        true,
        true,
        3,
        base,
    );
    assert_eq!(
        parked,
        WorkRetryPacing {
            delay_ns: RETRY_PROBE_NS,
            parked: true
        }
    );
}

#[test]
fn distinguishes_stale_runtime_holds_and_exact_replacement_diagnostics() {
    use CleanupFailureAction as Action;
    use CleanupFailureObservation as Seen;
    assert_eq!(cleanup_failure_action(Seen::StaleFence), Action::StaleFence);
    assert_eq!(
        cleanup_failure_action(Seen::StartupHold),
        Action::StartupHold
    );
    assert_eq!(cleanup_failure_action(Seen::LedgerHold), Action::LedgerHold);
    for detail in [
        "bound runtime process was replaced; durable recovery is pending",
        "retiring native runtime process was replaced",
    ] {
        assert_eq!(
            cleanup_failure_action(Seen::Unavailable(detail)),
            Action::ExternalRetry
        );
    }
    assert_eq!(
        cleanup_failure_action(Seen::Unavailable(
            "retiring native runtime process was replaced."
        )),
        Action::Retry
    );
    assert_eq!(cleanup_failure_action(Seen::Other), Action::Retry);
}
