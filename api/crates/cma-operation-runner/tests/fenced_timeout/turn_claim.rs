use cma_operation_runner::fenced_timeout::turn_claim_rules::*;
use cma_operation_runner::fenced_timeout::turn_rules::{SelectedCommand, TurnClaim};

#[test]
fn held_messages_do_not_hide_the_first_ready_control() {
    let held = TurnQueueRow { before_restart: false, holds_messages: true, message: true, ready: true };
    let ready = TurnQueueRow { before_restart: false, holds_messages: false, message: true, ready: true };
    let stop = TurnQueueRow { message: false, ..ready };
    let stale = TurnQueueRow { before_restart: true, ..held };
    assert_eq!(turn_queue(&[held, ready, stop, stop]), Some(2));
    assert_eq!(turn_queue(&[stale, ready, stop]), Some(1));
    assert_eq!(turn_queue(&[held, ready]), None);
    assert_eq!(turn_queue(&[]), None);
}

#[test]
fn only_the_observed_live_interrupt_keeps_its_exact_lane() {
    let seen = SelectedCommand { id: "stop", revision: 5 };
    let claim = TurnClaim { agent: "a", command: "stop", holder: "worker", fence: 7 };
    let facts = InterruptObservation {
        observed: seen, selected: Some(seen), same_record: true, interrupt: true,
        proposed: claim, agent: "a", now: Some(10), deadline: Some(11), deadline_text: "deadline",
    };
    let ask = |facts| turn_interrupt::<u64, u64>(facts, InterruptLane::Untried);
    assert_eq!(ask(facts), InterruptStep::Claim { agent: "a", holder: "worker", deadline: "deadline" });
    assert_eq!(ask(InterruptObservation { now: Some(11), ..facts }), InterruptStep::Stale);
    assert_eq!(ask(InterruptObservation { selected: None, ..facts }), InterruptStep::Stale);
    assert_eq!(ask(InterruptObservation { same_record: false, ..facts }), InterruptStep::Stale);
    assert_eq!(ask(InterruptObservation { interrupt: false, ..facts }), InterruptStep::Stale);
    assert_eq!(ask(InterruptObservation {
        selected: Some(SelectedCommand { id: "other", revision: 5 }), ..facts
    }), InterruptStep::Stale);
    assert_eq!(turn_interrupt::<u64, u64>(facts, InterruptLane::Busy), InterruptStep::Stale);
    assert_eq!(turn_interrupt::<u64, u64>(facts, InterruptLane::Failed(23)), InterruptStep::Failed(23));
    let finish = |actual, live| turn_interrupt::<_, u64>(facts, InterruptLane::Claimed {
        actual, live, result: ("command", "lane", "original row"),
    });
    assert_eq!(finish(Some(claim), true), InterruptStep::Granted(("command", "lane", "original row")));
    assert_eq!(finish(Some(claim), false), InterruptStep::Stale);
    assert_eq!(finish(None, true), InterruptStep::Stale);
    assert_eq!(finish(Some(TurnClaim { fence: 8, ..claim }), true), InterruptStep::Stale);
    assert_eq!(finish(Some(TurnClaim { holder: "other", ..claim }), true), InterruptStep::Stale);
}

#[test]
fn queue_priority_readiness_and_restart_order_are_exact() {
    let agent = TurnQueueAgent {
        restart_order: None, live: true, stopping: false, operation_blocks: false,
        timeout_blocks: false, ready: true, work_settled: true, active_turn: false,
        prior_messages_delivered: true, first_message_allows: true,
    };
    let facts = TurnQueueFacts {
        order: 7, replacement: true, message: true, onboarding: true, queued: true,
        waiting_channel: false, dispatched: false, live_lease: false, expired: false,
        deferred: false, agent: Some(agent),
    };
    let (priority, admitted) = turn_queue_entry(facts);
    assert_eq!(priority, (0, 7));
    assert!(admitted.ready && !admitted.holds_messages);
    let (_, deferred) = turn_queue_entry(TurnQueueFacts { deferred: true, ..facts });
    assert!(!deferred.ready && deferred.holds_messages);
    let (_, expired) = turn_queue_entry(TurnQueueFacts {
        expired: true, deferred: true, agent: Some(TurnQueueAgent { operation_blocks: true, ..agent }), ..facts
    });
    assert!(expired.ready && !expired.holds_messages);
    let (_, stale) = turn_queue_entry(TurnQueueFacts {
        agent: Some(TurnQueueAgent { restart_order: Some(7), ..agent }), ..facts
    });
    assert!(stale.before_restart && !stale.ready);
    let (_, terminal) = turn_queue_entry(TurnQueueFacts {
        agent: Some(TurnQueueAgent { live: false, timeout_blocks: true, ..agent }), ..facts
    });
    assert!(terminal.ready);
}

#[test]
fn lane_refusals_precede_the_exact_command_and_fence_update() {
    use TurnLaneAction::*;
    let facts = TurnLaneFacts {
        agent: "agent", command: "command", holder: "holder", expiry: "expiry",
        now: Some(10), expires_at: Some(20), valid_holder: true, last_order: 7,
        order: 7, lane_live: false, next_fence: 9, queued: true, expired: false,
        deferred: false, dispatched: false, same_agent: true, command_live: false, revision: 8,
    };
    assert_eq!(turn_lane(facts), Write {
        agent: "agent", command: "command", holder: "holder", expiry: "expiry",
        fence: 9, following_fence: 10, revision: 9,
    });
    assert_eq!(turn_lane(TurnLaneFacts { valid_holder: false, order: 8, ..facts }), Invalid);
    assert_eq!(turn_lane(TurnLaneFacts { expires_at: Some(71), ..facts }), Invalid);
    assert_eq!(turn_lane(TurnLaneFacts { order: 8, lane_live: true, ..facts }), Corrupt);
    assert_eq!(turn_lane(TurnLaneFacts { lane_live: true, next_fence: u64::MAX, ..facts }), Busy);
    assert_eq!(turn_lane(TurnLaneFacts { next_fence: i64::MAX as u64, queued: false, ..facts }), Corrupt);
    assert_eq!(turn_lane(TurnLaneFacts { deferred: true, revision: u64::MAX, ..facts }), Conflict);
    assert_eq!(turn_lane(TurnLaneFacts { revision: u64::MAX, ..facts }), Corrupt);
}
