use cma_operation_runner::agent_ownership::member_turns::{
    admission_end, departure_wakes_next, lane_is_kept, lanes_are_full, member_is_free,
    member_is_local, member_is_named, member_needs_permit, named_members, next_ticket, ticket_after,
    timing_is_recorded, turn_is_available, turn_state_after, uses_heartbeat_lane, waiter_is_live,
    write_priority, AdmissionEnd, Priority, TurnState, WaitingTickets, MAX_CACHED_MEMBER_LANES,
    MAX_CONSECUTIVE_PRIORITY_TURNS,
};

use cma_operation_runner::agent_ownership::member_timing::{enabled, AdmissionTiming};
use std::sync::{Arc, Mutex};
use tokio::time::{Duration, Instant};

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
fn arrival_numbers_rise_and_restart() {
    assert_eq!(ticket_after(0), 1);
    assert_eq!(ticket_after(u64::MAX - 1), u64::MAX);
    assert_eq!(ticket_after(u64::MAX), 0);
}

#[test]
fn only_the_selected_ticket_takes_a_free_member() {
    assert!(member_is_free(false));
    assert!(!member_is_free(true));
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
fn every_named_member_survives_in_input_order() {
    assert!(named_members(&[]).is_empty());
    assert!(named_members(&["", ""]).is_empty());
    assert_eq!(named_members(&["", "peer"]), ["peer"]);
    assert_eq!(named_members(&["peer", ""]), ["peer"]);
    assert_eq!(
        named_members(&["peer", "", "local", "peer"]),
        ["peer", "local", "peer"]
    );
}

#[test]
fn a_write_needs_a_permit_only_with_a_gate_and_a_member() {
    assert!(member_needs_permit("member-a", Some("member-b")));
    assert!(member_needs_permit("member-a", Some("")));
    assert!(!member_needs_permit("", Some("member-b")));
    assert!(!member_needs_permit("member-a", None));
    assert!(!member_needs_permit("", None));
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

struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn an_admission_is_recorded_only_while_its_debug_target_is_on() {
    for (level, recorded) in [(tracing::Level::DEBUG, true), (tracing::Level::INFO, false)] {
        let output = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(level)
            .with_ansi(false)
            .with_writer({
                let output = output.clone();
                move || Log(output.clone())
            })
            .finish();
        let _subscriber = tracing::subscriber::set_default(subscriber);
        let now = Instant::now();
        let deadline = now + Duration::from_millis(4);
        assert_eq!(enabled(), recorded);
        assert_eq!(timing_is_recorded(recorded), recorded);
        let timing = AdmissionTiming::start("member-a", "renew", now, deadline);
        assert_eq!(timing.is_some(), recorded);
        drop(timing);
        let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert_eq!(log.contains("queue_cancelled"), recorded, "{log}");
        assert!(!log.contains("member-a"));
    }
}
