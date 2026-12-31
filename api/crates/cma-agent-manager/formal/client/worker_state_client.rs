use cma_agent_manager::{
    first_worker_index, retained_worker_failures, supervisor_shutdown, worker_catalog,
    worker_exit_label, worker_initial_backoff, worker_restart, worker_retry, worker_update,
    worker_watch, WorkerPhase, WorkerStop,
};
use vstd::prelude::*;

verus! {

pub fn check_initial_backoff() {
    let delay = worker_initial_backoff();
    assert(delay == 1); // checks worker_initial_backoff_rule as worker_initial_backoff_rule with worker_state_client::check_initial_backoff in a_late_discovery_marks_unavailable_before_the_scheduling_deadline
}

pub fn check_catalog() {
    let roster = worker_catalog();
    let ghost required = seq![true, true, true, true, true, false, false, false, false, true, true, true, false, true];
    let ghost names = seq!["launches"@, "agent_commands"@, "sandbox_commands"@, "agents"@, "sandboxes"@, "sandbox_retirement_wakes"@, "outbox"@, "runtime_switch_refresh"@, "runtime_switch_activity"@, "workspaces"@, "sandbox_reconciliation"@, "agent_capacity_recovery"@, "agent_stale_turn_reconciliation"@, "agent_turn_timeout"@];
    assert(roster@.len() == 14 && forall|i: int| 0 <= i < 14 ==> (#[trigger] roster@[i]).1 == required[i] && roster@[i].0@ == names[i]); // checks worker_catalog_rule as worker_catalog_rule with worker_state_client::check_catalog in observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
    assert(roster@[0].1 && !roster@[5].1 && !roster@[12].1 && roster@[13].1);
}

pub fn check_exit_label(observation: Result<&Result<(), u8>, WorkerStop>) {
    let label = worker_exit_label(observation);
    let returned = worker_exit_label(Ok(&Ok::<(), u8>(())));
    let unwound = worker_exit_label(Ok(&Err(7u8)));
    let stopped = worker_exit_label::<u8>(Err(WorkerStop::Shutdown));
    let stalled = worker_exit_label::<u8>(Err(WorkerStop::Stall));
    assert(label@ == match observation { Ok(Ok(())) => "exit"@, Ok(Err(_)) => "panic"@, Err(WorkerStop::Shutdown) => "shutdown"@, Err(WorkerStop::Stall) => "stall"@ }); // checks worker_exit_label_rule as worker_exit_label_rule with worker_state_client::check_exit_label in a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    assert(returned@ == "exit"@ && unwound@ == "panic"@ && stopped@ == "shutdown"@ && stalled@ == "stall"@);
}

pub fn check_worker_index(workers: &[(&str, u8)], name: &str) {
    let index = first_worker_index(workers, name);
    let ghost claim = match index {
        None => forall|i: int| 0 <= i < workers.len() ==> (#[trigger] workers@[i]).0@ != name@,
        Some(i) => i < workers.len() && workers@[i as int].0@ == name@
            && forall|j: int| 0 <= j < i ==> (#[trigger] workers@[j]).0@ != name@,
    };
    assert(claim); // checks worker_index_rule as worker_index_rule with worker_state_client::check_worker_index in observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
    let examples = [("a", 1u8), ("b", 2u8), ("a", 3u8)];
    let first = first_worker_index(&examples, "a");
    let unknown = first_worker_index(&examples, "c");
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c"); }
    assert(first == Some(0usize) && unknown is None);
}

pub fn check_update(old: &WorkerPhase<u64>, requested: WorkerPhase<u64>, started: u64, now: u64) {
    let ghost target = requested;
    let update = worker_update(old, requested, started, now);
    let ghost claim = update.phase_started == if old.phase@ == target.phase@ && old.waiting@ == target.waiting@ { started } else { now }
        && update.available == (target.status@ == "running"@) && update.next == target
        && update.changed_status == (target.status@ != old.status@);
    assert(claim); // checks worker_update_rule as worker_update_rule with worker_state_client::check_update in observation_boundary::waiting_status_tracks_the_first_turn
    let before = WorkerPhase {status: "starting", phase: "scheduling", waiting: "one", wake: None::<u64>};
    let after = WorkerPhase {status: "running", phase: "scheduling", waiting: "two", wake: Some(7u64)};
    let changed = worker_update(&before, after, 1, 2);
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    assert(changed.phase_started == 2 && changed.available && changed.next.wake == Some(7u64));
}

pub fn check_restart(now: u64) {
    let restart = worker_restart(now);
    let ghost claim = !restart.observed_turn && restart.last_activity is None && restart.phase_started == now
        && restart.phase.wake == Some(now) && restart.phase.status@ == "starting"@
        && restart.phase.phase@ == "starting"@ && restart.phase.waiting@ == "startup"@;
    assert(claim); // checks worker_restart_rule as worker_restart_rule with worker_state_client::check_restart in a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    let sample = worker_restart(17u64);
    assert(sample.phase_started == 17 && sample.phase.wake == Some(17u64));
}

pub fn check_watch(wake: Option<u128>, discovery: Option<u128>) {
    let (next, restart, available) = worker_watch("running", wake, discovery);
    let ghost delayed = wake is Some && wake->0 >= 5_000_000_000;
    let ghost expired = discovery is Some && discovery->0 >= 6_000_000_000;
    proof { reveal_strlit("running"); reveal_strlit("starting"); reveal_strlit("suspected_stall"); }
    assert(restart == delayed && (next is Some) == (delayed || expired) && available == (!delayed && !expired)); // checks worker_watch_rule as worker_watch_rule with worker_state_client::check_watch in a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    let before = worker_watch("running", Some(4_999_999_999), Some(5_999_999_999));
    let at = worker_watch("running", Some(5_000_000_000), None);
    let discovery_only = worker_watch("running", None, Some(6_000_000_000));
    assert(before == (None::<&str>, false, true) && at.1 && !at.2);
    assert(discovery_only.0 is Some && !discovery_only.1 && !discovery_only.2);
}

pub fn check_shutdown(requested: bool, closed: bool) {
    let stop = supervisor_shutdown(requested, closed);
    assert(!stop == (!requested && !closed)); // checks supervisor_shutdown_rule as supervisor_shutdown_rule with worker_state_client::check_shutdown in a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    let requested = supervisor_shutdown(true, false);
    let closed = supervisor_shutdown(false, true);
    let open = supervisor_shutdown(false, false);
    assert(requested && closed && !open);
}

pub fn check_retry(observations: &[(u64, u128)], now: u64, previous: u64) {
    let retry = worker_retry(observations, now, previous);
    let count = retry.failures.len();
    let ghost retained = retained_worker_failures(observations@);
    proof {
        assert(retained.push(now).drop_last() =~= retained);
        assert(retained.push(now).last() == now);
        assert(retry.failures@.len() == count);
        assert(retained.len() <= usize::MAX);
    }
    let ghost claim = retry.failures@.len() == retained.len() + 1 && retry.failures@.last() == now
        && retry.failures@.drop_last() == retained
        && retry.backoff == if retained.len() == 0 { 1 } else { previous };
    assert(claim); // checks worker_retry_rule as worker_retry_rule with worker_state_client::check_retry in a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    let observations: &[(u64, u128)] = &[(1, 0), (2, 60_000_000_000), (3, 59_999_999_999)];
    let mixed = worker_retry(observations, 7u64, 4);
    let empty = worker_retry(&[], 7u64, 4);
    proof {
        reveal_with_fuel(retained_worker_failures, 5);
        assert(observations@ =~= seq![(1u64, 0u128), (2, 60_000_000_000), (3, 59_999_999_999)]);
        assert(retained_worker_failures(observations@) =~= seq![1u64, 3]);
        assert(retained_worker_failures(Seq::<(u64, u128)>::empty()) =~= Seq::<u64>::empty());
    }
    assert(mixed.failures@ =~= seq![1u64, 3, 7]);
    assert(mixed.backoff == 4 && mixed.delay_seconds == 4);
    assert(empty.failures@ =~= seq![7u64] && empty.backoff == 1 && empty.delay_seconds == 1);
}
}
