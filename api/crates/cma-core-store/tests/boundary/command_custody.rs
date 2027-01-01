use cma_core_store::agent_commands::command_custody_rules::{
    interrupt_claimed, launch_reservation_admitted, reconciliation_unchanged, LaunchReservation,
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
