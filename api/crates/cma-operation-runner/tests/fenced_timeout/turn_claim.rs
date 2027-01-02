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
