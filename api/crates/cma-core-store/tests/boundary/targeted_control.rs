use std::time::{Duration, SystemTime};

use cma_core_store::agent_commands::{
    targeted_control::{
        cancel_receipt, existing_control, limit_stop, require_live_cancel,
        rules::{
            control_holds_runtime, control_keeps_source, control_start, missing_control,
            next_control, stop_deadline, stop_is_live, ControlEnd, ControlMode, ControlStart,
            MissingControl, NextControl, ObservedRevision, StopDeadline,
        },
    },
    turn_cancel::{binding, read_turn_cancel},
};
use layer2_core::{
    rfc3339_at,
    sandbox::{
        agent_io::{
            AdmittedTargetedControl, AgentCommand, CommandLedgerError, TargetedControlInspection,
        },
        lifecycle::MajorOpKind,
    },
    seconds_from_rfc3339,
};

use crate::{queued_interrupt::command, turn_cancel::stop};

#[test]
fn a_bound_control_writes_its_fence_first() {
    assert_eq!(control_start(true), ControlStart::WriteFirst);
    assert_eq!(control_start(false), ControlStart::ReadFirst);
}

#[test]
fn an_uncertain_commit_is_never_repeated() {
    for (end, next) in [
        (
            ControlEnd::Driver {
                certainly_aborted: true,
            },
            NextControl::Again,
        ),
        (
            ControlEnd::Driver {
                certainly_aborted: false,
            },
            NextControl::Unavailable,
        ),
        (ControlEnd::CommitAborted, NextControl::Again),
        (ControlEnd::CommitUncertain, NextControl::Unavailable),
    ] {
        assert_eq!(next_control(end), next, "{end:?}");
    }
}

#[test]
fn a_repeat_keeps_the_kind_of_its_control() {
    for promotes in [false, true] {
        for promoted in [false, true] {
            let same = promotes == promoted;
            assert_eq!(
                control_keeps_source(ControlMode::Reserve, promotes, promoted),
                same
            );
            assert!(control_keeps_source(
                ControlMode::Lookup,
                promotes,
                promoted
            ));
            assert!(control_keeps_source(
                ControlMode::Inspect,
                promotes,
                promoted
            ));
        }
    }
}

#[test]
fn an_older_revision_is_never_admitted() {
    let seen = |expected, output_floor, has_presentation| ObservedRevision {
        expected,
        current: 9,
        output_floor,
        has_presentation,
    };
    let inspect = |seen| missing_control(ControlMode::Inspect, seen);
    for shown in [false, true] {
        for floor in [None, Some(7)] {
            assert_eq!(
                inspect(seen(6, floor, shown)),
                MissingControl::NeverAdmitted
            );
            assert_eq!(
                inspect(seen(9, floor, shown)),
                MissingControl::Missing { fenced: !shown }
            );
            assert_eq!(
                inspect(seen(10, floor, shown)),
                MissingControl::Missing { fenced: true }
            );
        }
        assert_eq!(inspect(seen(8, None, shown)), MissingControl::NeverAdmitted);
        for expected in [7, 8] {
            assert_eq!(
                inspect(seen(expected, Some(7), shown)),
                MissingControl::MissingAfterOutput { fenced: !shown }
            );
        }
        for expected in [6, 7, 8, 9, 10] {
            let seen = seen(expected, Some(7), shown);
            assert_eq!(
                missing_control(ControlMode::Lookup, seen),
                MissingControl::Missing { fenced: true }
            );
            assert_eq!(
                missing_control(ControlMode::Reserve, seen),
                MissingControl::Reserve {
                    output_advanced: expected == 7 || expected == 8
                }
            );
        }
    }
}

#[test]
fn a_stop_reaches_only_its_own_runtime() {
    assert!(control_holds_runtime(true, Some(4), Some(4)));
    assert!(control_holds_runtime(true, None, None));
    for (sent_to, running) in [(Some(4), Some(5)), (None, Some(4)), (Some(4), None)] {
        assert!(!control_holds_runtime(true, sent_to, running));
        assert!(control_holds_runtime(false, sent_to, running));
    }
}

#[test]
fn a_stop_ends_at_the_earlier_deadline() {
    let (admitted, limit) = ("2026-09-05T00:31:00Z", "2026-09-05T01:31:00Z");
    for (requested, deadline) in [
        ("2026-09-05T00:30:59Z", StopDeadline::Passed),
        (admitted, StopDeadline::Passed),
        ("2026-09-05T00:31:01Z", StopDeadline::Requested),
        (limit, StopDeadline::Requested),
        ("2026-09-05T01:31:01Z", StopDeadline::Limit),
        // The texts are compared as they are stored, also in another form.
        ("2026-09-05T00:31:00.5Z", StopDeadline::Passed),
        ("2026-09-05T01:31:00Z ", StopDeadline::Limit),
        ("", StopDeadline::Passed),
    ] {
        assert_eq!(stop_deadline(requested, admitted, limit), deadline);
        assert_eq!(requested <= admitted, deadline == StopDeadline::Passed);
    }

    let original = command(AgentCommand::Interrupt);
    let limit = MajorOpKind::Turn.hard_deadline();
    let mut late = original.clone();
    limit_stop(&mut late).unwrap();
    assert!(late.admitted_at > original.admitted_at);
    assert_eq!(
        seconds_from_rfc3339(&late.queue_deadline).unwrap()
            - seconds_from_rfc3339(&late.admitted_at).unwrap(),
        limit.as_secs()
    );

    let soon = rfc3339_at(SystemTime::now() + limit - Duration::from_secs(1));
    let mut early = original.clone();
    early.queue_deadline.clone_from(&soon);
    limit_stop(&mut early).unwrap();
    assert_eq!(early.queue_deadline, soon);

    let mut passed = original.clone();
    passed.queue_deadline = rfc3339_at(SystemTime::now() - Duration::from_secs(1));
    assert_eq!(limit_stop(&mut passed), Err(CommandLedgerError::Conflict));
}

#[test]
fn an_expired_stop_is_not_committed() {
    assert!(stop_is_live(true, false));
    assert!(!stop_is_live(true, true));
    assert!(stop_is_live(false, false));
    assert!(stop_is_live(false, true));

    let mut record = stop().control;
    assert_eq!(require_live_cancel(&record), Ok(()));
    record.queue_deadline = rfc3339_at(SystemTime::now() - Duration::from_secs(1));
    assert_eq!(
        require_live_cancel(&record),
        Err(CommandLedgerError::Conflict)
    );
}

#[test]
fn a_cancel_receipt_names_the_turn_it_may_end() {
    let stop = stop();
    let target = binding(&stop.row).unwrap().unwrap();
    let deadline = &stop.control.queue_deadline;
    let receipt = cancel_receipt(&stop.message, &target, 3, deadline).unwrap();
    assert_eq!(&receipt, stop.row.get_document("turn_cancel").unwrap());

    let mut row = stop.row.clone();
    row.insert("turn_cancel", receipt);
    assert!(read_turn_cancel(&row, &stop.control).unwrap().is_some());

    let mut unsent = stop.message.clone();
    unsent.work.dispatch = None;
    assert_eq!(
        cancel_receipt(&unsent, &target, 3, deadline),
        Err(CommandLedgerError::Corrupt)
    );
    assert_eq!(
        cancel_receipt(&stop.message, &target, u64::MAX, deadline),
        Err(CommandLedgerError::Corrupt)
    );
}

#[test]
fn only_a_found_control_is_returned() {
    let stop = stop();
    let control = AdmittedTargetedControl {
        binding: binding(&stop.row).unwrap().unwrap(),
        record: stop.control,
    };
    let found = TargetedControlInspection::Existing(Box::new(control.clone()));
    assert_eq!(existing_control(found), Some(control));
    for answer in [
        TargetedControlInspection::Missing,
        TargetedControlInspection::MissingAfterOutputAdvance,
        TargetedControlInspection::NotAdmitted,
    ] {
        assert_eq!(existing_control(answer), None);
    }
}
