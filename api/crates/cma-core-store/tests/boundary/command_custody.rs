use cma_core_store::agent_commands::command_custody_rules::{
    interrupt_claimed, interrupt_generation_matches, launch_reservation_admitted,
    plain_interrupt_response, plain_interrupt_target, reconciliation_unchanged, LaunchReservation,
};

const PLAIN: LaunchReservation = LaunchReservation {
    launch_guard: false,
    control_guard: false,
    queued_target: false,
    replacement: None,
    requested: false,
    interrupt: false,
};

#[test]
fn an_interrupt_is_claimed_only_as_the_observed_unexpired_command() {
    for answer in [Ok(true), Ok(false), Err("lane")] {
        assert_eq!(interrupt_claimed(true, true, false, || answer), answer);
    }
    for (same, interrupt, expired) in [
        (false, true, false),
        (true, false, false),
        (true, true, true),
        (false, false, true),
    ] {
        let refused: Result<bool, &str> =
            interrupt_claimed(same, interrupt, expired, || panic!("the lane was claimed"));
        assert_eq!(refused, Ok(false));
    }
}

#[test]
fn launch_authority_needs_its_guard_or_the_interrupt_of_its_turn() {
    // The guard of a launch admits exactly the commands of a launch.
    for interrupt in [true, false] {
        for requested in [true, false] {
            let launch = LaunchReservation {
                launch_guard: true,
                requested,
                interrupt,
                ..PLAIN
            };
            assert_eq!(launch_reservation_admitted(launch), requested);
            let exact = LaunchReservation {
                launch_guard: false,
                ..launch
            };
            assert_eq!(launch_reservation_admitted(exact), !requested);
        }
    }
    let control = LaunchReservation {
        control_guard: true,
        interrupt: true,
        ..PLAIN
    };
    for (queued_target, replacement, requested, interrupt, admitted) in [
        (false, None, true, true, true),
        (false, None, true, false, false),
        (true, None, true, true, false),
        (false, Some(false), true, true, false),
        (false, Some(true), true, true, false),
        (false, Some(true), false, true, false),
        (true, Some(false), false, true, true),
        (false, None, false, false, true),
        (true, None, false, true, true),
    ] {
        let reservation = LaunchReservation {
            queued_target,
            replacement,
            requested,
            interrupt,
            ..control
        };
        assert_eq!(
            launch_reservation_admitted(reservation),
            admitted,
            "{reservation:?}"
        );
    }
}

#[test]
fn only_a_checked_park_or_a_finished_command_is_left_alone() {
    for (dispatched, ended) in [(false, false), (false, true), (true, true)] {
        assert!(reconciliation_unchanged(
            dispatched,
            ended,
            || panic!("the park was read"),
            || panic!("the predecessor was read"),
        ));
    }
    assert!(reconciliation_unchanged(true, false, || true, || false));
    assert!(!reconciliation_unchanged(true, false, || true, || true));
    assert!(!reconciliation_unchanged(
        true,
        false,
        || false,
        || panic!("the predecessor was read"),
    ));
}

#[test]
fn plain_stop_targets_a_person_owned_running_turn() {
    use cma_conversation_types::sandbox::{agent_io::AgentSourceKind::*, AgentOperationKind::*};
    for source in [Api, UserInterface, Trigger, Channel, Onboarding] {
        for owned in [true, false] {
            for kind in [Interrupt, SendMessage, Steer, AnswerApproval] {
                for turn in [None, Some(0), Some(17)] {
                    for generation in [None, Some(0), Some(4)] {
                        let expected = if kind == Interrupt
                            && owned
                            && matches!(source, Api | UserInterface)
                            && turn == Some(17)
                            && generation == Some(4)
                        {
                            Some((17, 4))
                        } else {
                            None
                        };
                        assert_eq!(
                            plain_interrupt_target(kind, source, owned, turn, generation),
                            expected
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn plain_stop_requires_the_exact_open_response() {
    use cma_conversation_types::sandbox::{
        agent_io::AgentResponseStatus::*, AgentOperationKind::*,
    };
    let target = (17, 4);
    for kind in [SendMessage, Steer, Interrupt, AnswerApproval] {
        for status in [
            Queued,
            InProgress,
            WaitingAction,
            Completed,
            Failed,
            Cancelled,
        ] {
            for guild in [false, true] {
                for response in [None, Some("response")] {
                    for dispatch in [None, Some(target), Some((18, 4)), Some((17, 5))] {
                        let expected = if kind == SendMessage
                            && matches!(status, Queued | InProgress | WaitingAction)
                            && !guild
                            && dispatch == Some(target)
                        {
                            response
                        } else {
                            None
                        };
                        assert_eq!(
                            plain_interrupt_response(
                                target, kind, status, guild, response, dispatch
                            ),
                            expected
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_scoped_stop_cannot_dispatch_into_a_replacement_runtime() {
    for retained in [None, Some(4), Some(5)] {
        for current in [None, Some(4), Some(5)] {
            assert_eq!(
                interrupt_generation_matches(retained, current),
                retained.is_none() || retained == current
            );
        }
    }
}
