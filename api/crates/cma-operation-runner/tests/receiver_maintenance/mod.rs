use cma_operation_runner::receiver_maintenance::{
    admit_unconfirmed_retirement, cooperative_handoff_blocked, inactive_retirement_eligible, inactive_retirement_observation,
    membership_refresh_action, observe_maintenance_failure, observe_receiver_handoff,
    observe_renewal_failure_expiry,
    receiver_maintenance_plan, run_receiver_maintenance, MembershipRefresh,
    MembershipRefreshAction, ReceiverHandoffAction, ReceiverMaintenancePlan, ReceiverMaintenanceStep,
    ReceiverMaintenanceStep::*,
    ReceiverRetirementFacts, UnconfirmedRetirementCheck,
};
use cma_sandbox_domain::ownership::OwnershipError;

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
fn inactive_retirement_distinguishes_absence_from_read_failure() {
    use cma_sandbox_domain::status::AgentStatus;

    let retired = ReceiverRetirementFacts::<u8, u8> {
        status: AgentStatus::Stopped,
        active_turn: None,
        stop_request: None,
        operation: None,
        cleanup_count: 0,
    };
    assert_eq!(inactive_retirement_observation::<u8, u8>(Err(())), None);
    assert_eq!(inactive_retirement_observation::<u8, u8>(Ok(None)), Some(true));
    assert_eq!(inactive_retirement_observation(Ok(Some(retired))), Some(true));
    let working = ReceiverRetirementFacts { active_turn: Some(7), ..retired };
    assert_eq!(inactive_retirement_observation(Ok(Some(working))), Some(false));
}

#[test]
fn cooperative_handoff_waits_for_both_work_sources() {
    assert!(!cooperative_handoff_blocked(0, None));
    assert!(cooperative_handoff_blocked(1, None));
    assert!(cooperative_handoff_blocked(0, Some(7)));
    assert!(cooperative_handoff_blocked(1, Some(7)));
}

#[test]
fn maintenance_failure_samples_expiry_only_for_unavailability() {
    use std::cell::Cell;
    use OwnershipError::*;

    let unavailable = Unavailable("member write timed out".into());
    for (error, expired, expected_samples, expected) in [
        (unavailable.clone(), false, 1, unavailable.clone()),
        (unavailable, true, 1, Stale),
        (Stale, true, 0, Stale),
        (IncompatibleProtocol, true, 0, IncompatibleProtocol),
        (Invalid("member row".into()), true, 0, Invalid("member row".into())),
    ] {
        let samples = Cell::new(0);
        let reported = observe_maintenance_failure(error, || {
            samples.set(samples.get() + 1);
            expired
        });
        assert_eq!(samples.get(), expected_samples);
        assert_eq!(reported, expected);
    }
}

#[test]
fn renewal_failure_attributes_expiry_only_to_an_admitted_phase() {
    use std::cell::Cell;
    use OwnershipError::*;

    for (phase, error, expired, expected_samples, expected) in [
        ("ownership_maintenance", Stale, true, 1, true),
        ("membership_view", Stale, false, 1, false),
        ("membership_view", Stale, true, 1, true),
        ("receiver_housekeeping", Stale, true, 0, false),
        ("lifecycle_renewal", Stale, true, 0, false),
        ("membership_view ", Stale, true, 0, false),
        ("membership_view", Unavailable("member write timed out".into()), true, 0, false),
        ("ownership_maintenance", Invalid("member row".into()), true, 0, false),
        ("membership_view", IncompatibleProtocol, true, 0, false),
    ] {
        let samples = Cell::new(0);
        let attributed = observe_renewal_failure_expiry(phase, &error, || {
            samples.set(samples.get() + 1);
            expired
        });
        assert_eq!(samples.get(), expected_samples);
        assert_eq!(attributed, expected);
    }
}

#[test]
fn unconfirmed_retirement_reads_only_the_admitted_prefix() {
    use UnconfirmedRetirementCheck::*;

    let checks = [Retiring, Cancelled, Current, Unpublished, Contained];
    for (first_refusal, expected_prefix) in [
        (Some(Retiring), 1),
        (Some(Cancelled), 2),
        (Some(Current), 3),
        (Some(Unpublished), 4),
        (Some(Contained), 5),
        (None, 5),
    ] {
        let mut reads = Vec::new();
        let accepted = admit_unconfirmed_retirement(|check| {
            reads.push(check);
            if check == Retiring {
                first_refusal != Some(check)
            } else {
                first_refusal == Some(check)
            }
        });
        assert_eq!(reads, checks[..expected_prefix]);
        assert_eq!(accepted, first_refusal.is_none());
    }
}

#[test]
fn receiver_handoff_samples_cancellation_only_after_failure() {
    use std::cell::Cell;
    use ReceiverHandoffAction::*;

    for (observed, cancelled, expected_samples, expected) in [
        (Ok(true), true, 0, ReturnStatus(true)),
        (Ok(false), true, 0, ReturnStatus(false)),
        (Err("store unavailable"), false, 1, ReturnError("store unavailable")),
        (Err("receiver failed"), true, 1, RecheckCancelled("receiver failed")),
    ] {
        let samples = Cell::new(0);
        let action = observe_receiver_handoff(observed, || {
            samples.set(samples.get() + 1);
            cancelled
        });
        assert_eq!(samples.get(), expected_samples);
        assert_eq!(action, expected);
    }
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

#[tokio::test]
async fn receiver_maintenance_awaits_steps_in_order() {
    use ReceiverMaintenanceStep::*;

    let legacy = [
        PollAcquisitions,
        RetireInactive,
        RetryContained,
        ClearCompletedTimings,
        RecoverUnconfirmed,
        MaintainHandoffs,
    ];
    let contained = [ServiceRetirements];
    for (contains_failures, fail_at, expected) in [
        (false, None, legacy.as_slice()),
        (false, Some(RetryContained), &legacy[..3]),
        (true, None, contained.as_slice()),
        (true, Some(ServiceRetirements), contained.as_slice()),
    ] {
        let mut calls = Vec::new();
        let result =
            run_receiver_maintenance(contains_failures, &mut calls, |calls, step| async move {
                calls.push((step, "started"));
                tokio::task::yield_now().await;
                calls.push((step, "completed"));
                if fail_at == Some(step) {
                    Err(OwnershipError::Stale)
                } else {
                    Ok(calls)
                }
            })
            .await;
        assert_eq!(
            calls,
            expected
                .iter()
                .flat_map(|&step| [(step, "started"), (step, "completed")])
                .collect::<Vec<_>>()
        );
        if fail_at.is_some() {
            assert_eq!(result, Err(OwnershipError::Stale));
        } else {
            assert_eq!(result, Ok(()));
        }
    }
}
