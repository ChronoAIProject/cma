use cma_conversation_service::agent_schedule_rules::{
    agent_task_class_count, agent_task_classes, AgentTaskClass,
    agent_dedicated_pickup,
    agent_start_slot,
    agent_dedicated_pickup_answers,
    agent_dedicated_pickup_rule,
    agent_start_slot_answer,
    agent_start_slot_rule,
    agent_control_capacity_with,
    agent_ordinary_after_probe,
    agent_wake_after_admission,
    agent_control_capacity_with_rule,
    agent_ordinary_after_probe_rule,
    agent_wake_after_admission_rule,
    agent_control_one_interrupt_count,
    agent_one_admitted_wake_answer,
    agent_idle_one_wake_answer, agent_idle_tick_with, agent_idle_tick_with_rule,
    agent_ordinary_poll_with, agent_ordinary_poll_with_rule, agent_poll_one_interrupt_answer,
    agent_discovery_advance, agent_discovery_cursor, agent_remember_retry, agent_terminal_wake,
    agent_idle_tick, agent_normal_tick, agent_reconciliation_delay, AgentExecutionRead,
    AgentReconciliationDelay, AgentDiscovery, AgentDiscoveryAdvance, agent_ordinary_poll, agent_ordinary_wake, agent_probe_controls, agent_queue_index,
    agent_queue_lane, AgentQueueLane,
};
use vstd::prelude::*;

verus! {

pub fn check_agent_ordinary_poll() {
    let eligible = agent_ordinary_poll(7, 8, false, false);
    let full = agent_ordinary_poll(8, 8, false, false);
    let reading = agent_ordinary_poll(7, 8, true, false);
    let interrupt = agent_ordinary_poll(7, 8, false, true);
    assert(eligible && !full && !reading && !interrupt); // checks agent_ordinary_poll_rule with agent_schedule_rules_client::check_agent_ordinary_poll in agent_schedule_rules::ordinary_poll_requires_capacity_without_pending_read_or_interrupt
}

pub fn check_agent_ordinary_wake() {
    let standalone = agent_ordinary_wake(true, false, 1);
    let dedicated_empty = agent_ordinary_wake(true, true, 0);
    let dedicated_queued = agent_ordinary_wake(true, true, 1);
    let busy = agent_ordinary_wake(false, false, 0);
    assert(standalone && dedicated_empty && !dedicated_queued && !busy); // checks agent_ordinary_wake_rule with agent_schedule_rules_client::check_agent_ordinary_wake in agent_schedule_rules::ordinary_wake_requires_empty_queue_only_with_dedicated_pickup
}

pub fn check_agent_probe_controls() {
    let idle = agent_probe_controls(false, false, 0, false, 7, 8);
    let reading = agent_probe_controls(true, false, 0, false, 7, 8);
    let exhausted = agent_probe_controls(false, true, 0, false, 7, 8);
    let queued = agent_probe_controls(false, false, 1, false, 7, 8);
    let cursor = agent_probe_controls(false, false, 0, true, 7, 8);
    let full = agent_probe_controls(false, false, 0, false, 8, 8);
    assert(!idle && reading && exhausted && queued && cursor && full); // checks agent_probe_controls_rule with agent_schedule_rules_client::check_agent_probe_controls in agent_schedule_rules::probes_controls_at_each_original_trigger
}

pub fn check_agent_queue_lane() {
    let full = agent_queue_lane(8, 8, 2, 3);
    let room = agent_queue_lane(6, 8, 0, 2);
    let reserved = agent_queue_lane(7, 8, 0, 1);
    let prefer_ordinary = agent_queue_lane(6, 8, 4, 5);
    let prefer_interrupt = agent_queue_lane(6, 8, 3, 5);
    assert(full is InterruptOnly && room is Oldest && reserved == (AgentQueueLane::Prefer { interrupt: true, reserve_remaining: true }) && prefer_ordinary == (AgentQueueLane::Prefer { interrupt: false, reserve_remaining: false }) && prefer_interrupt == (AgentQueueLane::Prefer { interrupt: true, reserve_remaining: false })); // checks agent_queue_lane_rule with agent_schedule_rules_client::check_agent_queue_lane in agent_schedule_rules::preserves_overflow_fifo_reservation_and_tie_precedence
}

pub fn check_agent_queue_index() {
    let mixed = [false, true, true];
    let ordinary = [false, false];
    let force = agent_queue_index(AgentQueueLane::InterruptOnly, &mixed);
    let required = agent_queue_index(AgentQueueLane::InterruptOnly, &ordinary);
    let oldest = agent_queue_index(AgentQueueLane::Oldest, &mixed);
    let reserve = agent_queue_index(AgentQueueLane::Prefer { interrupt: true, reserve_remaining: true }, &ordinary);
    let fallback = agent_queue_index(AgentQueueLane::Prefer { interrupt: true, reserve_remaining: false }, &ordinary);
    let preferred = agent_queue_index(AgentQueueLane::Prefer { interrupt: true, reserve_remaining: false }, &mixed);
    assert(force == Some(1) && required is None && oldest == Some(0) && reserve is None && fallback == Some(0) && preferred == Some(1)); // checks agent_queue_index_rule with agent_schedule_rules_client::check_agent_queue_index in agent_schedule_rules::keeps_first_matching_position_and_exact_oldest_fallback
}

pub fn check_agent_discovery_cursor(ordinary: u64, interrupt: u64) {
    let first = agent_discovery_cursor(0, Some(ordinary), Some(interrupt));
    let queued = agent_discovery_cursor(1, Some(ordinary), Some(interrupt));
    let no_cursor = agent_discovery_cursor(1, Some(ordinary), None);
    assert(first == AgentDiscovery::Ordinary(Some(ordinary)) && queued == AgentDiscovery::Interrupts(Some(interrupt)) && no_cursor == AgentDiscovery::Interrupts(None)); // checks agent_discovery_cursor_rule with agent_schedule_rules_client::check_agent_discovery_cursor in agent_schedule_rules::uses_the_cursor_for_only_the_selected_read_lane
}

pub fn check_agent_discovery_advance(next: u64) {
    let control_page = agent_discovery_advance(true, None::<u64>, Some(next), 0);
    let first_empty = agent_discovery_advance(false, None::<u64>, None::<u64>, 0);
    let last_empty = agent_discovery_advance(false, Some(next), None::<u64>, 0);
    let nonempty = agent_discovery_advance(false, None::<u64>, Some(next), 1);
    assert(control_page == AgentDiscoveryAdvance::InterruptOnly(Some(next)) && first_empty == AgentDiscoveryAdvance::Ordinary(None, true) && last_empty == AgentDiscoveryAdvance::Ordinary(None, false) && nonempty == AgentDiscoveryAdvance::Ordinary(Some(next), false)); // checks agent_discovery_advance_rule with agent_schedule_rules_client::check_agent_discovery_advance in agent_schedule_rules::only_an_empty_first_ordinary_page_marks_idle
}

pub fn check_agent_terminal_wake(agent: &str) {
    proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
    let exact = agent_terminal_wake(agent, Some(agent));
    let other = agent_terminal_wake("agent-a", Some("agent-b"));
    let absent = agent_terminal_wake(agent, None);
    assert(exact && !other && !absent); // checks agent_terminal_wake_rule with agent_schedule_rules_client::check_agent_terminal_wake in agent_schedule_rules::only_the_original_waiting_agent_releases_backoff
}

pub fn check_agent_remember_retry() {
    let pending = agent_remember_retry(false, 1, 7, 8);
    let woken = agent_remember_retry(true, 1, 7, 8);
    let zero = agent_remember_retry(false, 0, 7, 8);
    let full = agent_remember_retry(false, 1, 8, 8);
    assert(pending && !woken && !zero && !full); // checks agent_remember_retry_rule with agent_schedule_rules_client::check_agent_remember_retry in agent_schedule_rules::does_not_defer_woken_zero_delay_or_full_cache_work
}

pub fn check_agent_normal_tick() {
    let unpaced = agent_normal_tick(false, true);
    let keep_reading = agent_normal_tick(true, false);
    let paced_idle = agent_normal_tick(true, true);
    assert(unpaced && keep_reading && !paced_idle); // checks agent_normal_tick_rule with agent_schedule_rules_client::check_agent_normal_tick in agent_schedule_rules::only_a_paced_empty_lane_skips_the_normal_tick
}

pub fn check_agent_idle_tick() {
    let eligible = agent_idle_tick(true, true, true);
    let unpaced = agent_idle_tick(false, true, true);
    let busy = agent_idle_tick(true, false, true);
    let held = agent_idle_tick(true, true, false);
    assert(eligible && !unpaced && !busy && !held); // checks agent_idle_tick_rule with agent_schedule_rules_client::check_agent_idle_tick in agent_schedule_rules::fallback_tick_obeys_pacing_empty_discovery_and_wake_permission
}

pub fn check_agent_reconciliation_delay(delay: u64) {
    let dispatched = agent_reconciliation_delay(AgentExecutionRead::Completed(delay), true);
    let ordinary = agent_reconciliation_delay(AgentExecutionRead::Completed(delay), false);
    let failed = agent_reconciliation_delay::<u64>(AgentExecutionRead::Other, true);
    let terminated = agent_reconciliation_delay::<u64>(AgentExecutionRead::Terminated, true);
    let ordinary_failure = agent_reconciliation_delay::<u64>(AgentExecutionRead::Other, false);
    assert(dispatched == (AgentReconciliationDelay::Keep { delay, fold: true }) && ordinary == (AgentReconciliationDelay::Keep { delay, fold: false }) && failed == (AgentReconciliationDelay::Calculate { terminated: false }) && terminated == (AgentReconciliationDelay::Calculate { terminated: true }) && ordinary_failure is None); // checks agent_reconciliation_delay_rule with agent_schedule_rules_client::check_agent_reconciliation_delay in agent_schedule_rules::retains_completed_delay_and_reconciles_only_dispatched_failures
}

pub fn check_agent_ordinary_poll_with() {
    let absent = || -> (pending: bool) ensures !pending { false };
    let allowed = agent_ordinary_poll_with(0, 8, false, absent);
    let active = || -> (pending: bool) ensures pending { true };
    let held = agent_ordinary_poll_with(0, 8, false, active);
    let absent = || -> (pending: bool) ensures !pending { false };
    let full = agent_ordinary_poll_with(8, 8, false, absent);
    assert(allowed && !held && !full); // checks agent_ordinary_poll_with_rule with agent_schedule_rules_client::check_agent_ordinary_poll_with in agent_schedule_rules::reads_queued_interrupts_only_after_the_ordinary_gate
}

pub fn check_agent_idle_tick_with() {
    let ready = || -> (wake: bool) ensures wake { true };
    let due = agent_idle_tick_with(true, true, ready);
    let held = || -> (wake: bool) ensures !wake { false };
    let not_due = agent_idle_tick_with(true, true, held);
    let ready = || -> (wake: bool) ensures wake { true };
    let unpaced = agent_idle_tick_with(false, true, ready);
    assert(due && !not_due && !unpaced); // checks agent_idle_tick_with_rule with agent_schedule_rules_client::check_agent_idle_tick_with in agent_schedule_rules::consults_wake_only_for_paced_empty_discovery
}


proof fn ordinary_poll_has_one_result<R: FnOnce() -> bool>(
    active: usize, limit: usize, polling: bool, read: R, first: bool, second: bool,
)
    requires
        agent_poll_one_interrupt_answer(active, limit, polling, read),
        agent_ordinary_poll_with_rule(active, limit, polling, read, first),
        agent_ordinary_poll_with_rule(active, limit, polling, read, second),
    ensures first == second,
{
}

proof fn idle_tick_has_one_result<R: FnOnce() -> bool>(
    paced: bool, empty: bool, read: R, first: bool, second: bool,
)
    requires
        agent_idle_one_wake_answer(paced, empty, read),
        agent_idle_tick_with_rule(paced, empty, read, first),
        agent_idle_tick_with_rule(paced, empty, read, second),
    ensures first == second,
{
}

proof fn disclose_control_count<R: FnOnce() -> usize>(count: R, answer: usize)
    requires
        count.requires(()),
        count.ensures((), answer),
        forall |other: usize| #[trigger] count.ensures((), other) ==> other == answer,
    ensures agent_control_one_interrupt_count(8, 8, count),
{
    assert forall |a: usize, b: usize|
        #[trigger] count.ensures((), a) && #[trigger] count.ensures((), b)
        implies a == b by {}
}

pub fn check_agent_control_capacity_with() {
    let unused = || -> (count: usize) requires false { 4 };
    let ordinary = agent_control_capacity_with(7, 8, unused);
    let three = || -> (count: usize) ensures count == 3 { 3 };
    proof { disclose_control_count(three, 3); }
    let admitted = agent_control_capacity_with(8, 8, three);
    let four = || -> (count: usize) ensures count == 4 { 4 };
    proof { disclose_control_count(four, 4); }
    let held = agent_control_capacity_with(8, 8, four);
    assert(ordinary && admitted && !held); // checks agent_control_capacity_with_rule with agent_schedule_rules_client::check_agent_control_capacity_with in agent_schedule_rules::counts_interrupts_only_when_ordinary_capacity_is_full
}

proof fn control_capacity_has_one_result<R: FnOnce() -> usize>(
    active: usize, limit: usize, count: R, first: bool, second: bool,
)
    requires
        agent_control_one_interrupt_count(active, limit, count),
        agent_control_capacity_with_rule(active, limit, count, first),
        agent_control_capacity_with_rule(active, limit, count, second),
    ensures first == second,
{
}

pub fn check_agent_ordinary_after_probe() {
    let scheduled = agent_ordinary_after_probe(true, 5, None);
    let declined = agent_ordinary_after_probe(true, 5, Some(false));
    let preempted = agent_ordinary_after_probe(true, 5, Some(true));
    let empty = agent_ordinary_after_probe(true, 0, Some(true));
    let paced = agent_ordinary_after_probe(false, 0, None);
    assert(scheduled && declined && !preempted && empty && !paced); // checks agent_ordinary_after_probe_rule with agent_schedule_rules_client::check_agent_ordinary_after_probe in agent_schedule_rules::ordinary_tick_obeys_due_backlog_and_reached_control_result
}

pub fn check_agent_wake_after_admission() {
    let absent = || -> (ready: bool) requires false { true };
    let absent = agent_wake_after_admission(false, absent, true);
    let blocked = || -> (ready: bool) ensures !ready { false };
    let dedicated = agent_wake_after_admission(true, blocked, true);
    let blocked = || -> (ready: bool) ensures !ready { false };
    let held = agent_wake_after_admission(true, blocked, false);
    let ready = || -> (ready: bool) ensures ready { true };
    let ordinary = agent_wake_after_admission(true, ready, false);
    assert(!absent && dedicated && !held && ordinary); // checks agent_wake_after_admission_rule with agent_schedule_rules_client::check_agent_wake_after_admission in agent_schedule_rules::admission_checks_ordinary_before_using_the_control_wake
}

proof fn admitted_wake_has_one_result<R: FnOnce() -> bool>(
    admission: bool, ordinary: R, control: bool, first: bool, second: bool,
)
    requires
        agent_one_admitted_wake_answer(admission, ordinary),
        agent_wake_after_admission_rule(admission, ordinary, control, first),
        agent_wake_after_admission_rule(admission, ordinary, control, second),
    ensures first == second,
{
}

pub fn check_agent_dedicated_pickup() {
    let unread = || -> (out: bool) requires false { false };
    let pending = || -> (out: bool) requires false { false };
    let no_room = agent_dedicated_pickup(false, unread, pending);
    let queued = || -> (out: bool) ensures out { true };
    let pending = || -> (out: bool) requires false { false };
    let already_queued = agent_dedicated_pickup(true, queued, pending);
    let empty = || -> (out: bool) ensures !out { false };
    let pending = || -> (out: bool) ensures out { true };
    let already_reading = agent_dedicated_pickup(true, empty, pending);
    let empty = || -> (out: bool) ensures !out { false };
    let pending = || -> (out: bool) ensures !out { false };
    let available = agent_dedicated_pickup(true, empty, pending);
    assert(!no_room && !already_queued && !already_reading && available); // checks agent_dedicated_pickup_rule with agent_schedule_rules_client::check_agent_dedicated_pickup in agent_schedule_rules::dedicated_pickup_only_reads_each_reached_guard
}

proof fn dedicated_pickup_has_one_result<Q: FnOnce() -> bool, P: FnOnce() -> bool>(
    capacity: bool, queued: Q, pending: P, first: bool, second: bool,
)
    requires
        agent_dedicated_pickup_answers(capacity, queued, pending),
        agent_dedicated_pickup_rule(capacity, queued, pending, first),
        agent_dedicated_pickup_rule(capacity, queued, pending, second),
    ensures first == second,
{
}

pub fn check_agent_start_slot() {
    let insert = || -> (out: bool) requires false { true };
    let late = agent_start_slot(Some(1), insert);
    let insert = || -> (out: bool) ensures out { true };
    let due = agent_start_slot(Some(0), insert);
    let insert = || -> (out: bool) ensures !out { false };
    let active = agent_start_slot(None, insert);
    assert(!late && due && !active); // checks agent_start_slot_rule with agent_schedule_rules_client::check_agent_start_slot in agent_schedule_rules::positive_backoff_skips_insertion_and_the_exact_deadline_allows_it
}

proof fn start_slot_has_one_result<R: FnOnce() -> bool>(
    remaining_ns: Option<u128>, insert: R, first: bool, second: bool,
)
    requires
        agent_start_slot_answer(remaining_ns, insert),
        agent_start_slot_rule(remaining_ns, insert, first),
        agent_start_slot_rule(remaining_ns, insert, second),
    ensures first == second,
{
}



pub fn every_registered_interrupt_and_pickup_counts() {
    reveal_with_fuel(agent_task_classes, 5);
    let tasks = [AgentTaskClass::Other, AgentTaskClass::Interrupt, AgentTaskClass::Pickup, AgentTaskClass::Interrupt];
    let interrupts = agent_task_class_count(&tasks, AgentTaskClass::Interrupt);
    let pickup = agent_task_class_count(&tasks, AgentTaskClass::Pickup);
    let absent = agent_task_class_count(&[], AgentTaskClass::Interrupt);
    assert(interrupts == 2 && pickup == 1 && absent == 0); // checks agent_task_class_count_rule with agent_schedule_rules_client::every_registered_interrupt_and_pickup_counts in agent_schedule_rules::every_registered_interrupt_and_pickup_counts
}

}
