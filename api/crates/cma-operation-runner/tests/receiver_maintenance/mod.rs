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
    use cma_sandbox_domain::status::AgentStatus::*;

    let idle = ReceiverRetirementFacts::<u8, u8> {
        status: Deleted,
        active_turn: None,
        stop_request: None,
        operation: None,
        cleanup_count: 0,
    };
    for status in [Stopped, Failed, Deleted] {
        assert!(inactive_retirement_eligible(ReceiverRetirementFacts { status, ..idle }));
    }
    for status in [Starting, Ready, Working, WaitingApproval, Paused, Stopping, Restarting, Deleting] {
        assert!(!inactive_retirement_eligible(ReceiverRetirementFacts { status, ..idle }));
    }
    for blocked in [
        ReceiverRetirementFacts { active_turn: Some(7), ..idle },
        ReceiverRetirementFacts { stop_request: Some(2), ..idle },
        ReceiverRetirementFacts { operation: Some(3), ..idle },
        ReceiverRetirementFacts { cleanup_count: 1, ..idle },
    ] {
        assert!(!inactive_retirement_eligible(blocked));
    }
}

#[test]
fn cooperative_handoff_waits_for_both_work_sources() {
    assert!(!cooperative_handoff_blocked(0, None));
    assert!(cooperative_handoff_blocked(1, None));
    assert!(cooperative_handoff_blocked(0, Some(7)));
    assert!(cooperative_handoff_blocked(1, Some(7)));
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
