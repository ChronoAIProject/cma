use cma_conversation_service::agent_schedule_rules::{
    agent_dedicated_pickup,
    agent_start_slot,
    agent_control_capacity_with,
    agent_ordinary_after_probe,
    agent_wake_after_admission,
    agent_idle_tick_with, agent_ordinary_poll_with,
    agent_discovery_advance, agent_discovery_cursor, agent_remember_retry, agent_terminal_wake,
    agent_idle_tick, agent_normal_tick, agent_reconciliation_delay, AgentExecutionRead,
    AgentReconciliationDelay, AgentDiscovery, AgentDiscoveryAdvance, agent_ordinary_poll, agent_ordinary_wake, agent_probe_controls, agent_queue_index,
    agent_queue_lane, AgentQueueLane,
};

#[test]
fn reads_queued_interrupts_only_after_the_ordinary_gate() {
    assert!(!agent_ordinary_poll_with(8, 8, false, || panic!("full")));
    assert!(!agent_ordinary_poll_with(0, 8, true, || panic!("pending")));
    assert!(agent_ordinary_poll_with(0, 8, false, || false));
    assert!(!agent_ordinary_poll_with(0, 8, false, || true));
}

#[test]
fn consults_wake_only_for_paced_empty_discovery() {
    assert!(!agent_idle_tick_with(false, true, || panic!("unpaced")));
    assert!(!agent_idle_tick_with(true, false, || panic!("ordinary read")));
    assert!(agent_idle_tick_with(true, true, || true));
    assert!(!agent_idle_tick_with(true, true, || false));
}

#[test]
fn ordinary_poll_requires_capacity_without_pending_read_or_interrupt() {
    assert!(agent_ordinary_poll(7, 8, false, false));
    assert!(!agent_ordinary_poll(8, 8, false, false));
    assert!(!agent_ordinary_poll(7, 8, true, false));
    assert!(!agent_ordinary_poll(7, 8, false, true));
}

#[test]
fn ordinary_wake_requires_empty_queue_only_with_dedicated_pickup() {
    assert!(agent_ordinary_wake(true, false, 1));
    assert!(agent_ordinary_wake(true, true, 0));
    assert!(!agent_ordinary_wake(true, true, 1));
    assert!(!agent_ordinary_wake(false, false, 0));
}

#[test]
fn probes_controls_at_each_original_trigger() {
    assert!(!agent_probe_controls(false, false, 0, false, 7, 8));
    assert!(agent_probe_controls(true, false, 0, false, 7, 8));
    assert!(agent_probe_controls(false, true, 0, false, 7, 8));
    assert!(agent_probe_controls(false, false, 1, false, 7, 8));
    assert!(agent_probe_controls(false, false, 0, true, 7, 8));
    assert!(agent_probe_controls(false, false, 0, false, 8, 8));
}

#[test]
fn preserves_overflow_fifo_reservation_and_tie_precedence() {
    assert_eq!(agent_queue_lane(8, 8, 2, 1), AgentQueueLane::InterruptOnly);
    assert_eq!(agent_queue_lane(6, 8, 0, 2), AgentQueueLane::Oldest);
    assert_eq!(
        agent_queue_lane(7, 8, 0, 1),
        AgentQueueLane::Prefer { interrupt: true, reserve_remaining: true },
    );
    assert_eq!(
        agent_queue_lane(6, 8, 4, 5),
        AgentQueueLane::Prefer { interrupt: false, reserve_remaining: false },
    );
    assert_eq!(
        agent_queue_lane(6, 8, 3, 5),
        AgentQueueLane::Prefer { interrupt: true, reserve_remaining: false },
    );
}

#[test]
fn keeps_first_matching_position_and_exact_oldest_fallback() {
    let overflow = AgentQueueLane::InterruptOnly;
    let reserve = AgentQueueLane::Prefer { interrupt: true, reserve_remaining: true };
    let open = AgentQueueLane::Prefer { interrupt: true, reserve_remaining: false };
    assert_eq!(agent_queue_index(overflow, &[false, true, true]), Some(1));
    assert_eq!(agent_queue_index(overflow, &[false]), None);
    assert_eq!(agent_queue_index(AgentQueueLane::Oldest, &[false, true]), Some(0));
    assert_eq!(agent_queue_index(reserve, &[false]), None);
    assert_eq!(agent_queue_index(open, &[false]), Some(0));
    assert_eq!(agent_queue_index(open, &[false, true, true]), Some(1));
}

#[test]
fn uses_the_cursor_for_only_the_selected_read_lane() {
    assert_eq!(agent_discovery_cursor(0, Some("a"), Some("b")), AgentDiscovery::Ordinary(Some("a")));
    assert_eq!(agent_discovery_cursor(1, Some("a"), Some("b")), AgentDiscovery::Interrupts(Some("b")));
    assert_eq!(agent_discovery_cursor(1, Some("a"), None), AgentDiscovery::Interrupts(None));
}

#[test]
fn only_an_empty_first_ordinary_page_marks_idle() {
    assert_eq!(agent_discovery_advance(true, None::<&str>, Some("next"), 0), AgentDiscoveryAdvance::InterruptOnly(Some("next")));
    assert_eq!(agent_discovery_advance(false, None::<&str>, None::<&str>, 0), AgentDiscoveryAdvance::Ordinary(None, true));
    assert_eq!(agent_discovery_advance(false, Some("before"), None::<&str>, 0), AgentDiscoveryAdvance::Ordinary(None, false));
    assert_eq!(agent_discovery_advance(false, None::<&str>, Some("next"), 1), AgentDiscoveryAdvance::Ordinary(Some("next"), false));
}

#[test]
fn only_the_original_waiting_agent_releases_backoff() {
    assert!(agent_terminal_wake("agent-a", Some("agent-a")));
    assert!(!agent_terminal_wake("agent-a", Some("agent-b")));
    assert!(!agent_terminal_wake("agent-a", None));
}

#[test]
fn does_not_defer_woken_zero_delay_or_full_cache_work() {
    assert!(agent_remember_retry(false, 1, 7, 8));
    assert!(!agent_remember_retry(true, 1, 7, 8));
    assert!(!agent_remember_retry(false, 0, 7, 8));
    assert!(!agent_remember_retry(false, 1, 8, 8));
}

#[test]
fn only_a_paced_empty_lane_skips_the_normal_tick() {
    assert!(agent_normal_tick(false, true));
    assert!(agent_normal_tick(true, false));
    assert!(!agent_normal_tick(true, true));
}

#[test]
fn fallback_tick_obeys_pacing_empty_discovery_and_wake_permission() {
    assert!(agent_idle_tick(true, true, true));
    assert!(!agent_idle_tick(false, true, true));
    assert!(!agent_idle_tick(true, false, true));
    assert!(!agent_idle_tick(true, true, false));
}

#[test]
fn retains_completed_delay_and_reconciles_only_dispatched_failures() {
    assert_eq!(
        agent_reconciliation_delay(AgentExecutionRead::Completed(250), true),
        AgentReconciliationDelay::Keep { delay: 250, fold: true },
    );
    assert_eq!(
        agent_reconciliation_delay(AgentExecutionRead::Completed(250), false),
        AgentReconciliationDelay::Keep { delay: 250, fold: false },
    );
    assert_eq!(
        agent_reconciliation_delay::<u64>(AgentExecutionRead::Other, true),
        AgentReconciliationDelay::Calculate { terminated: false },
    );
    assert_eq!(
        agent_reconciliation_delay::<u64>(AgentExecutionRead::Terminated, true),
        AgentReconciliationDelay::Calculate { terminated: true },
    );
    assert_eq!(
        agent_reconciliation_delay::<u64>(AgentExecutionRead::Terminated, false),
        AgentReconciliationDelay::None,
    );
}

#[test]
fn counts_interrupts_only_when_ordinary_capacity_is_full() {
    assert!(agent_control_capacity_with(7, 8, || panic!("ordinary slot available")));
    assert!(agent_control_capacity_with(8, 8, || 3));
    assert!(!agent_control_capacity_with(8, 8, || 4));
    assert!(!agent_control_capacity_with(9, 9, || 4));
}

#[test]
fn ordinary_tick_obeys_due_backlog_and_reached_control_result() {
    assert!(agent_ordinary_after_probe(true, 2, None));
    assert!(agent_ordinary_after_probe(true, 2, Some(false)));
    assert!(!agent_ordinary_after_probe(true, 2, Some(true)));
    assert!(agent_ordinary_after_probe(true, 0, Some(true)));
    assert!(!agent_ordinary_after_probe(false, 0, None));
}

#[test]
fn admission_checks_ordinary_before_using_the_control_wake() {
    assert!(!agent_wake_after_admission(false, || panic!("no admission"), true));
    let mut read = false;
    assert!(agent_wake_after_admission(true, || { read = true; false }, true));
    assert!(read);
    assert!(!agent_wake_after_admission(true, || false, false));
    assert!(agent_wake_after_admission(true, || true, false));
}

#[test]
fn dedicated_pickup_only_reads_each_reached_guard() {
    assert!(!agent_dedicated_pickup(false, || panic!("no capacity"), || panic!("no capacity")));
    assert!(!agent_dedicated_pickup(true, || true, || panic!("already queued")));
    assert!(!agent_dedicated_pickup(true, || false, || true));
    assert!(agent_dedicated_pickup(true, || false, || false));
}

#[test]
fn positive_backoff_skips_insertion_and_the_exact_deadline_allows_it() {
    assert!(!agent_start_slot(Some(1), || panic!("not due")));
    assert!(agent_start_slot(Some(0), || true));
    assert!(!agent_start_slot(None, || false));
}


#[test]
fn every_registered_interrupt_and_pickup_counts() {
    use cma_conversation_service::agent_schedule_rules::{agent_task_class_count, AgentTaskClass};
    use AgentTaskClass::{Interrupt, Other, Pickup};
    let tasks = [Other, Interrupt, Pickup, Interrupt];
    assert_eq!(agent_task_class_count(&tasks, Interrupt), 2);
    assert_eq!(agent_task_class_count(&tasks, Pickup), 1);
    assert_eq!(agent_task_class_count(&[], Interrupt), 0);
}
