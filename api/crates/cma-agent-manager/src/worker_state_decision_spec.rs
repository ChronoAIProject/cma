verus! {

pub open spec fn worker_initial_backoff_rule(delay: u64) -> bool {
    delay == 1
}

pub open spec fn worker_catalog_rule(catalog: Seq<(&str, bool)>) -> bool {
    &&& catalog.len() == 14
    &&& catalog[0].0@ == "launches"@
    &&& catalog[1].0@ == "agent_commands"@
    &&& catalog[2].0@ == "sandbox_commands"@
    &&& catalog[3].0@ == "agents"@
    &&& catalog[4].0@ == "sandboxes"@
    &&& catalog[5].0@ == "sandbox_retirement_wakes"@
    &&& catalog[6].0@ == "outbox"@
    &&& catalog[7].0@ == "runtime_switch_refresh"@
    &&& catalog[8].0@ == "runtime_switch_activity"@
    &&& catalog[9].0@ == "workspaces"@
    &&& catalog[10].0@ == "sandbox_reconciliation"@
    &&& catalog[11].0@ == "agent_capacity_recovery"@
    &&& catalog[12].0@ == "agent_stale_turn_reconciliation"@
    &&& catalog[13].0@ == "agent_turn_timeout"@
    &&& forall|i: int| 0 <= i < catalog.len() ==> (#[trigger] catalog[i]).1
        == !(5 <= i <= 8 || i == 12)
}

pub open spec fn worker_exit_label_rule<E>(
    observation: Result<&Result<(), E>, WorkerStop>, label: &str,
) -> bool {
    match observation {
        Ok(result) => (label@ == "exit"@ && result is Ok) || (label@ == "panic"@ && result is Err),
        Err(stop) => (label@ == "shutdown"@ && stop is Shutdown)
            || (label@ == "stall"@ && stop is Stall),
    }
}

pub open spec fn worker_index_rule<T>(workers: Seq<(&str, T)>, name: &str, index: Option<usize>) -> bool {
    match index {
        None => forall|i: int| 0 <= i < workers.len() ==> (#[trigger] workers[i]).0@ != name@,
        Some(i) => i < workers.len() && workers[i as int].0@ == name@
            && forall|j: int| 0 <= j < i ==> (#[trigger] workers[j]).0@ != name@,
    }
}

pub open spec fn worker_update_rule<T>(
    previous: &WorkerPhase<T>, requested: WorkerPhase<T>, started: T, now: T, update: WorkerUpdate<T>,
) -> bool {
    update.next == requested
        && update.changed_status == (requested.status@ != previous.status@)
        && update.available == (requested.status@ == "running"@)
        && update.phase_started == if previous.phase@ == requested.phase@ && previous.waiting@ == requested.waiting@ {
            started
        } else {
            now
        }
}

pub open spec fn worker_restart_rule<T>(now: T, restart: WorkerRestart<T>) -> bool {
    restart.phase.status@ == "starting"@ && restart.phase.phase@ == "starting"@
        && restart.phase.waiting@ == "startup"@ && restart.phase.wake == Some(now)
        && restart.phase_started == now && restart.last_activity is None && !restart.observed_turn
}

pub open spec fn worker_watch_rule(
    status: &str, wake_age: Option<u128>, discovery_age: Option<u128>,
    plan: (Option<&str>, bool, bool),
) -> bool {
    let scheduling = wake_age is Some && wake_age->0 >= 5_000_000_000;
    let probe = discovery_age is Some && discovery_age->0 >= 6_000_000_000;
    crate::restart::worker_stall_rule(status, scheduling, probe, (plan.0, plan.1))
        && plan.2 == ((if plan.0 is Some { plan.0->0@ } else { status@ }) == "running"@)
}

pub open spec fn supervisor_shutdown_rule(requested: bool, closed: bool, stop: bool) -> bool {
    stop == (requested || closed)
}

pub open spec fn retained_worker_failures<T>(observed: Seq<(T, u128)>) -> Seq<T>
    decreases observed.len(),
{
    if observed.len() == 0 {
        Seq::empty()
    } else {
        let prior = retained_worker_failures(observed.drop_last());
        let (failure, age) = observed.last();
        if age < 60_000_000_000 { prior.push(failure) } else { prior }
    }
}

pub open spec fn worker_retry_rule<T>(
    observed: Seq<(T, u128)>, now: T, previous_backoff: u64, retry: WorkerRetry<T>,
) -> bool {
    let prior = retained_worker_failures(observed);
    retry.failures@ == prior.push(now)
        && crate::restart::reset_backoff_rule(prior.len() as usize, previous_backoff, retry.backoff)
        && crate::restart::restart_delay_rule(retry.failures@.len() as usize, retry.backoff,
            (retry.status, retry.delay_seconds))
}
}
