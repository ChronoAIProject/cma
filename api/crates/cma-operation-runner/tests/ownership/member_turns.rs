use cma_operation_runner::agent_ownership::member_turns::{
    admission_end, departure_wakes_next, lane_is_kept, lanes_are_full, member_is_local,
    member_is_named, next_ticket, turn_is_available, turn_state_after, uses_heartbeat_lane,
    waiter_is_live, write_priority, AdmissionEnd, Priority, TurnState, WaitingTickets,
    MAX_CACHED_MEMBER_LANES, MAX_CONSECUTIVE_PRIORITY_TURNS,
};

const FRESH: TurnState = TurnState {
    interrupt_due: false,
    priority_turns: 0,
};

#[test]
fn each_class_gets_its_turn() {
    let all = WaitingTickets {
        normal: Some(1),
        maintenance: Some(2),
        interrupt: Some(3),
    };
    let due = TurnState {
        interrupt_due: true,
        ..FRESH
    };
    assert_eq!(next_ticket(&all, &FRESH), Some(2));
    assert_eq!(next_ticket(&all, &due), Some(3));
    let below = MAX_CONSECUTIVE_PRIORITY_TURNS - 1;
    for (priority_turns, expected) in [(below, 2), (below + 1, 1), (usize::MAX, 1)] {
        let turns = TurnState {
            priority_turns,
            ..FRESH
        };
        assert_eq!(next_ticket(&all, &turns), Some(expected));
        let without_normal = WaitingTickets {
            normal: None,
            ..all
        };
        assert_eq!(next_ticket(&without_normal, &turns), Some(2));
    }
    let stop_only = WaitingTickets {
        maintenance: None,
        ..all
    };
    assert_eq!(next_ticket(&stop_only, &FRESH), Some(3));
    let renew_only = WaitingTickets {
        interrupt: None,
        ..all
    };
    assert_eq!(next_ticket(&renew_only, &due), Some(2));
    let normal_only = WaitingTickets {
        interrupt: None,
        ..stop_only
    };
    assert_eq!(next_ticket(&normal_only, &due), Some(1));
    let nobody = WaitingTickets {
        normal: None,
        ..normal_only
    };
    assert_eq!(next_ticket(&nobody, &due), None);
}

#[test]
fn only_the_selected_ticket_takes_a_free_member() {
    assert!(turn_is_available(false, Some(7), 7));
    assert!(!turn_is_available(true, Some(7), 7));
    assert!(!turn_is_available(false, Some(8), 7));
    assert!(!turn_is_available(false, None, 7));
}

#[test]
fn a_turn_leaves_the_fairness_state() {
    let maintenance = Some(Priority::Maintenance);
    let interrupt = Some(Priority::Interrupt);
    for (priority, interrupts, normals, turns, due, next) in [
        (maintenance, 1, 1, 0, true, 1),
        (maintenance, 0, 1, 1, false, 2),
        (maintenance, 1, 0, 1, true, 0),
        (interrupt, 1, 1, 1, false, 2),
        (interrupt, 0, 0, 1, false, 0),
        (None, 1, 1, 2, false, 0),
        (maintenance, 0, 1, usize::MAX, false, usize::MAX),
    ] {
        assert_eq!(
            turn_state_after(priority, interrupts, normals, turns),
            TurnState {
                interrupt_due: due,
                priority_turns: next,
            }
        );
    }
}

#[test]
fn a_deadline_ends_the_wait() {
    assert!(waiter_is_live(1));
    assert!(!waiter_is_live(0));
    assert!(!waiter_is_live(-1));
}

#[test]
fn a_departure_wakes_only_when_the_turn_was_its_own() {
    assert!(departure_wakes_next(false, 5, Some(7), 7));
    assert!(departure_wakes_next(false, 0, Some(8), 7));
    assert!(departure_wakes_next(false, 0, None, 7));
    assert!(!departure_wakes_next(false, 5, Some(8), 7));
    assert!(!departure_wakes_next(false, 5, None, 7));
    assert!(!departure_wakes_next(true, 0, Some(7), 7));
}

#[test]
fn operations_keep_their_class() {
    for operation in [
        "heartbeat",
        "drain",
        "renew",
        "renew_batch",
        "renew_lifecycle",
    ] {
        assert_eq!(write_priority(operation), Some(Priority::Maintenance));
    }
    assert_eq!(write_priority("agent_interrupt"), Some(Priority::Interrupt));
    for operation in [
        "",
        "acquire",
        "release",
        "renewal",
        "Heartbeat",
        "agent_interrupts",
    ] {
        assert_eq!(write_priority(operation), None);
    }
}

#[test]
fn only_the_local_heartbeat_leaves_the_lane() {
    assert!(uses_heartbeat_lane("heartbeat", "member-a", "member-a"));
    assert!(!uses_heartbeat_lane("heartbeat", "member-b", "member-a"));
    assert!(!uses_heartbeat_lane("renew", "member-a", "member-a"));
}

#[test]
fn a_full_cache_drops_idle_foreign_lanes() {
    assert!(!lanes_are_full(MAX_CACHED_MEMBER_LANES - 1));
    assert!(lanes_are_full(MAX_CACHED_MEMBER_LANES));
    assert!(lane_is_kept("member-a", "member-a", 1));
    assert!(lane_is_kept("member-b", "member-a", 2));
    assert!(!lane_is_kept("member-b", "member-a", 1));
}

#[test]
fn a_local_effect_names_this_process() {
    assert!(member_is_named("member-a"));
    assert!(!member_is_named(""));
    assert!(member_is_local("member-a", Some("member-a")));
    assert!(!member_is_local("member-b", Some("member-a")));
    assert!(!member_is_local("", Some("")));
    assert!(!member_is_local("member-a", None));
}

#[test]
fn an_admission_ends_released_expired_or_cancelled() {
    assert_eq!(admission_end(Some(0), 0), AdmissionEnd::Released);
    assert_eq!(admission_end(Some(3), 5), AdmissionEnd::Released);
    assert_eq!(admission_end(None, 1), AdmissionEnd::QueueCancelled);
    assert_eq!(admission_end(None, 0), AdmissionEnd::QueueDeadline);
    assert_eq!(admission_end(None, -1), AdmissionEnd::QueueDeadline);
}
