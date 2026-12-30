use cma_operation_runner::receiver_maintenance::{
    cooperative_handoff_blocked, inactive_retirement_eligible, membership_refresh_action,
    receiver_maintenance_plan, MembershipRefresh, MembershipRefreshAction, ReceiverMaintenancePlan,
    ReceiverMaintenanceStep::*, ReceiverRetirementFacts,
};

#[test]
fn receiver_maintenance_plan_uses_policy_and_preserves_order() {
    assert_eq!(
        receiver_maintenance_plan(true),
        ReceiverMaintenancePlan::Contained(ServiceRetirements)
    );
    assert_eq!(
        receiver_maintenance_plan(false),
        ReceiverMaintenancePlan::Legacy([
            PollAcquisitions,
            RetireInactive,
            RetryContained,
            ClearCompletedTimings,
            RecoverUnconfirmed,
            MaintainHandoffs,
        ])
    );
}

#[test]
fn inactive_retirement_requires_terminal_status_and_no_work() {
    let idle = ReceiverRetirementFacts {
        terminal: true,
        active_turn: false,
        stop_requested: false,
        operation_pending: false,
        cleanup_pending: false,
    };
    assert!(inactive_retirement_eligible(idle));
    for blocked in [
        ReceiverRetirementFacts {
            terminal: false,
            ..idle
        },
        ReceiverRetirementFacts {
            active_turn: true,
            ..idle
        },
        ReceiverRetirementFacts {
            stop_requested: true,
            ..idle
        },
        ReceiverRetirementFacts {
            operation_pending: true,
            ..idle
        },
        ReceiverRetirementFacts {
            cleanup_pending: true,
            ..idle
        },
    ] {
        assert!(!inactive_retirement_eligible(blocked));
    }
}

#[test]
fn cooperative_handoff_waits_for_both_work_sources() {
    assert!(!cooperative_handoff_blocked(false, false));
    assert!(cooperative_handoff_blocked(true, false));
    assert!(cooperative_handoff_blocked(false, true));
    assert!(cooperative_handoff_blocked(true, true));
}

#[test]
fn membership_refresh_distinguishes_retry_drain_and_failure() {
    use MembershipRefresh::*;
    use MembershipRefreshAction::{ClearRetry, Fail, RetryAfterMs, Stop};

    assert_eq!(membership_refresh_action::<&str>(Confirmed), ClearRetry);
    assert_eq!(
        membership_refresh_action::<&str>(Unconfirmed),
        RetryAfterMs(250)
    );
    assert_eq!(
        membership_refresh_action::<&str>(Unavailable),
        RetryAfterMs(250)
    );
    assert_eq!(
        membership_refresh_action::<&str>(Stale { draining: true }),
        Stop
    );
    assert_eq!(
        membership_refresh_action::<&str>(Stale { draining: false }),
        MembershipRefreshAction::Stale
    );
    assert_eq!(
        membership_refresh_action(Failed("invalid view")),
        Fail("invalid view")
    );
}
