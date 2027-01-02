verus! {

pub open spec fn agent_ordinary_poll_rule(
    active: usize, limit: usize, polling: bool, queued_interrupt: bool, allowed: bool,
) -> bool {
    allowed <==> active < limit && !queued_interrupt && !polling
}

pub open spec fn agent_ordinary_wake_rule(
    poll: bool, dedicated: bool, queued: usize, allowed: bool,
) -> bool {
    allowed <==> poll && (dedicated ==> queued == 0)
}

pub open spec fn agent_probe_controls_rule(
    polling: bool, discovery_empty: bool, queued: usize, cursor: bool,
    active: usize, limit: usize, probe: bool,
) -> bool {
    !probe <==> !polling && !discovery_empty && queued == 0 && !cursor && active < limit
}

pub open spec fn agent_queue_lane_rule(
    active: usize, limit: usize, interrupts: usize, queued: usize, lane: AgentQueueLane,
) -> bool {
    let left = (limit as int) - active as int;
    let reserve = limit > 2 && left == 1 && interrupts == 0;
    match lane {
        AgentQueueLane::InterruptOnly => left <= 0,
        AgentQueueLane::Oldest => left > 0 && !reserve && queued as int <= left,
        AgentQueueLane::Prefer { interrupt, reserve_remaining } =>
            left > 0 && (reserve || queued as int > left)
                && reserve_remaining == reserve
                && (interrupt <==> 2 * (interrupts as int) <= active as int),
    }
}

pub open spec fn agent_queue_index_rule(
    lane: AgentQueueLane, queue: &[bool], selected: Option<usize>,
) -> bool {
    match lane {
        AgentQueueLane::InterruptOnly => agent_first_queue_item(queue@, true, None, selected),
        AgentQueueLane::Oldest => selected == Some(0),
        AgentQueueLane::Prefer { interrupt, reserve_remaining } =>
            agent_first_queue_item(queue@, interrupt, if reserve_remaining { None } else { Some(0) }, selected),
    }
}

pub open spec fn agent_first_queue_item(
    queue: Seq<bool>, interrupt: bool, fallback: Option<usize>, selected: Option<usize>,
) -> bool {
    ((exists |index: int| 0 <= index < queue.len() && #[trigger] queue[index] == interrupt)
        ==> (selected matches Some(index) && index < queue.len() && queue[index as int] == interrupt
            && (forall |before: int| 0 <= before < index ==> #[trigger] queue[before] != interrupt)))
    && ((forall |index: int| 0 <= index < queue.len() ==> #[trigger] queue[index] != interrupt)
        ==> selected == fallback)
}

pub open spec fn agent_queue_selection_inputs(
    lane: AgentQueueLane, interrupt: bool, fallback: Option<usize>,
) -> bool {
    match lane {
        AgentQueueLane::InterruptOnly => interrupt && fallback is None,
        AgentQueueLane::Oldest => false,
        AgentQueueLane::Prefer { interrupt: wanted, reserve_remaining } =>
            interrupt == wanted && fallback == if reserve_remaining { None } else { Some(0) },
    }
}

pub open spec fn agent_discovery_cursor_rule<Cursor>(
    queued: usize, ordinary: &Option<Cursor>, interrupts: &Option<Cursor>,
    request: &AgentDiscovery<Cursor>,
) -> bool {
    match request {
        AgentDiscovery::Ordinary(original) => queued == 0 && original == ordinary,
        AgentDiscovery::Interrupts(original) => queued != 0 && original == interrupts,
    }
}

pub open spec fn agent_discovery_advance_rule<Cursor, Previous>(
    interrupt_only: bool, previous: &Option<Previous>, received: &Option<Cursor>,
    page_items: usize, update: &AgentDiscoveryAdvance<Cursor>,
) -> bool {
    match update {
        AgentDiscoveryAdvance::InterruptOnly(cursor) => interrupt_only && cursor == received,
        AgentDiscoveryAdvance::Ordinary(cursor, empty) =>
            !interrupt_only && cursor == received
                && (*empty <==> previous is None && received is None && page_items == 0),
    }
}

pub open spec fn agent_terminal_wake_rule(terminal: &str, waiting: Option<&str>, wake: bool) -> bool {
    wake <==> (waiting matches Some(agent) && agent@ == terminal@)
}

pub open spec fn agent_remember_retry_rule(
    woken: bool, delay_ns: u128, count: usize, limit: usize, remember: bool,
) -> bool {
    remember <==> count < limit && delay_ns != 0 && !woken
}

pub open spec fn agent_normal_tick_rule(paced: bool, empty: bool, due: bool) -> bool {
    !due <==> paced && empty
}

pub open spec fn agent_idle_tick_rule(paced: bool, empty: bool, can_wake: bool, due: bool) -> bool {
    due <==> paced && empty && can_wake
}

pub open spec fn agent_reconciliation_delay_rule<Delay>(
    observed: &AgentExecutionRead<Delay>, dispatched: bool,
    action: &AgentReconciliationDelay<Delay>,
) -> bool {
    match action {
        AgentReconciliationDelay::Keep { delay, fold } =>
            observed matches AgentExecutionRead::Completed(original)
                && delay == original && fold == dispatched,
        AgentReconciliationDelay::Calculate { terminated } =>
            dispatched && !(observed is Completed) && (*terminated <==> observed is Terminated),
        AgentReconciliationDelay::None => !dispatched && !(observed is Completed),
    }
}

pub open spec fn agent_ordinary_can_inspect(active: usize, limit: usize, polling: bool) -> bool {
    !polling && active < limit
}

#[verifier::prophetic]
pub open spec fn agent_ordinary_poll_with_rule<R: FnOnce() -> bool>(
    active: usize, limit: usize, polling: bool, queued_interrupt: R, allowed: bool,
) -> bool {
    if agent_ordinary_can_inspect(active, limit, polling) {
        exists |pending: bool| #[trigger] queued_interrupt.ensures((), pending)
            && agent_ordinary_poll_rule(active, limit, polling, pending, allowed)
    } else {
        !allowed
    }
}

pub open spec fn agent_idle_can_inspect(paced: bool, empty: bool) -> bool {
    paced && empty
}

#[verifier::prophetic]
pub open spec fn agent_idle_tick_with_rule<R: FnOnce() -> bool>(
    paced: bool, empty: bool, can_wake: R, due: bool,
) -> bool {
    if agent_idle_can_inspect(paced, empty) {
        exists |wake: bool| #[trigger] can_wake.ensures((), wake)
            && agent_idle_tick_rule(paced, empty, wake, due)
    } else {
        !due
    }
}

#[verifier::prophetic]
pub open spec fn agent_poll_one_interrupt_answer<R: FnOnce() -> bool>(
    active: usize, limit: usize, polling: bool, queued_interrupt: R,
) -> bool {
    agent_ordinary_can_inspect(active, limit, polling)
        ==> agent_scheduler_one_bool(queued_interrupt)
}

#[verifier::prophetic]
pub open spec fn agent_idle_one_wake_answer<R: FnOnce() -> bool>(
    paced: bool, empty: bool, can_wake: R,
) -> bool {
    agent_idle_can_inspect(paced, empty) ==> agent_scheduler_one_bool(can_wake)
}

#[verifier::prophetic]
pub open spec fn agent_scheduler_one_bool<R: FnOnce() -> bool>(read: R) -> bool {
    read.requires(()) && read.ensures((), true) != read.ensures((), false)
}

#[verifier::prophetic]
pub open spec fn agent_control_one_interrupt_count<R: FnOnce() -> usize>(
    active: usize, limit: usize, count: R,
) -> bool {
    active >= limit ==> {
        &&& count.requires(())
        &&& exists |n: usize| #[trigger] count.ensures((), n)
        &&& forall |a: usize, b: usize|
            #[trigger] count.ensures((), a) && #[trigger] count.ensures((), b) ==> a == b
    }
}

#[verifier::prophetic]
pub open spec fn agent_control_capacity_with_rule<R: FnOnce() -> usize>(
    active: usize, limit: usize, count: R, allowed: bool,
) -> bool {
    if active < limit {
        allowed
    } else {
        exists |n: usize| #[trigger] count.ensures((), n)
            && (allowed <==> 2 * (n as int + 1) <= limit as int)
    }
}

pub open spec fn agent_ordinary_after_probe_rule(
    due: bool, queued: usize, probed: Option<bool>, poll: bool,
) -> bool {
    poll <==> due && (queued == 0 || !(probed matches Some(true)))
}

#[verifier::prophetic]
pub open spec fn agent_one_admitted_wake_answer<R: FnOnce() -> bool>(
    admission: bool, ordinary: R,
) -> bool {
    admission ==> agent_scheduler_one_bool(ordinary)
}

#[verifier::prophetic]
pub open spec fn agent_wake_after_admission_rule<R: FnOnce() -> bool>(
    admission: bool, ordinary: R, control: bool, wake: bool,
) -> bool {
    if admission {
        exists |ready: bool| #[trigger] ordinary.ensures((), ready)
            && (wake <==> ready || control)
    } else {
        !wake
    }
}

#[verifier::prophetic]
pub open spec fn agent_dedicated_pickup_answers<Q: FnOnce() -> bool, P: FnOnce() -> bool>(
    capacity: bool, queued: Q, pending: P,
) -> bool {
    &&& (capacity ==> agent_scheduler_one_bool(queued))
    &&& (capacity && queued.ensures((), false) ==> agent_scheduler_one_bool(pending))
}

#[verifier::prophetic]
pub open spec fn agent_dedicated_pickup_rule<Q: FnOnce() -> bool, P: FnOnce() -> bool>(
    capacity: bool, queued: Q, pending: P, allowed: bool,
) -> bool {
    if capacity {
        exists |has_interrupt: bool| #[trigger] queued.ensures((), has_interrupt)
            && (if has_interrupt { !allowed } else {
                exists |prior_read: bool| #[trigger] pending.ensures((), prior_read)
                    && (allowed <==> !prior_read)
            })
    } else {
        !allowed
    }
}

#[verifier::prophetic]
pub open spec fn agent_start_slot_answer<R: FnOnce() -> bool>(
    remaining_ns: Option<u128>, insert: R,
) -> bool {
    !(remaining_ns matches Some(remaining) && remaining > 0) ==> agent_scheduler_one_bool(insert)
}

#[verifier::prophetic]
pub open spec fn agent_start_slot_rule<R: FnOnce() -> bool>(
    remaining_ns: Option<u128>, insert: R, start: bool,
) -> bool {
    if remaining_ns matches Some(remaining) && remaining > 0 {
        !start
    } else {
        insert.ensures((), start)
    }
}

pub open spec fn agent_task_classes(tasks: Seq<AgentTaskClass>, class: AgentTaskClass) -> nat
    decreases tasks.len()
{
    if tasks.len() == 0 {
        0
    } else {
        agent_task_classes(tasks.drop_last(), class) + if tasks.last() == class { 1nat } else { 0nat }
    }
}

pub open spec fn agent_task_class_count_rule(tasks: Seq<AgentTaskClass>, class: AgentTaskClass, count: usize) -> bool {
    count as nat == agent_task_classes(tasks, class)
}

}
