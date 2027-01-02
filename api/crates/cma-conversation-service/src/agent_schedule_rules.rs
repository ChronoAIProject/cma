//! Decisions shared by the Agent command scheduler's ordinary and interrupt lanes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_schedule_rules_spec.rs");

// Rule — An ordinary read may start below capacity with no ordinary read or queued interrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures agent_ordinary_poll_rule(active, limit, polling, queued_interrupt, allowed)))]
pub fn agent_ordinary_poll(active: usize, limit: usize, polling: bool, queued_interrupt: bool) -> bool {
    !polling && active < limit && !queued_interrupt
}

// Rule — An installed dedicated pickup path also requires the ordinary queue to be empty for an ordinary wake.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures agent_ordinary_wake_rule(poll, dedicated, queued, allowed)))]
pub fn agent_ordinary_wake(poll: bool, dedicated: bool, queued: usize) -> bool {
    poll && (!dedicated || queued == 0)
}

// Rule — Preserve the dedicated read trigger when ordinary occupancy, discovery state or the cursor requires a probe.
#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures agent_probe_controls_rule(polling, discovery_empty, queued, cursor, active, limit, probe)))]
pub fn agent_probe_controls(
    polling: bool,
    discovery_empty: bool,
    queued: usize,
    cursor: bool,
    active: usize,
    limit: usize,
) -> bool {
    polling || discovery_empty || queued != 0 || cursor || active >= limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentQueueLane {
    InterruptOnly,
    Oldest,
    Prefer { interrupt: bool, reserve_remaining: bool },
}

// Rule — Preserve forced interrupt selection, oldest-first admission and the last-slot reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures agent_queue_lane_rule(active, limit, interrupts, queued, lane)))]
pub fn agent_queue_lane(active: usize, limit: usize, interrupts: usize, queued: usize) -> AgentQueueLane {
    if active >= limit {
        return AgentQueueLane::InterruptOnly;
    }
    let reserve_remaining = limit > 2 && active == limit - 1 && interrupts == 0;
    if !reserve_remaining && queued <= limit - active {
        AgentQueueLane::Oldest
    } else {
        AgentQueueLane::Prefer { interrupt: interrupts <= active / 2, reserve_remaining }
    }
}

// Rule — Find the first requested class in FIFO order and fall back only when the original reservation permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures agent_queue_index_rule(lane, queue, selected)))]
pub fn agent_queue_index(lane: AgentQueueLane, queue: &[bool]) -> Option<usize> {
    let (interrupt, fallback) = match lane {
        AgentQueueLane::InterruptOnly => (true, None),
        AgentQueueLane::Oldest => return Some(0),
        AgentQueueLane::Prefer { interrupt, reserve_remaining } => {
            (interrupt, if reserve_remaining { None } else { Some(0) })
        }
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= queue@.len(),
            !matches!(lane, AgentQueueLane::Oldest),
            agent_queue_selection_inputs(lane, interrupt, fallback),
            forall |earlier: int| 0 <= earlier < index ==> #[trigger] queue@[earlier] != interrupt,
        decreases queue@.len() - index
    ))]
    while index < queue.len() {
        if queue[index] == interrupt {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(agent_first_queue_item(queue@, interrupt, fallback, Some(index)));
            }
            return Some(index);
        }
        index += 1;
    }
    fallback
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentDiscovery<Cursor> {
    Ordinary(Option<Cursor>),
    Interrupts(Option<Cursor>),
}

// Rule — Carry exactly the assigned cursor for FIFO reads or for an interrupt lookahead while ordinary work is queued.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures agent_discovery_cursor_rule(queued, &ordinary, &interrupts, &request)))]
pub fn agent_discovery_cursor<Cursor>(
    queued: usize,
    ordinary: Option<Cursor>,
    interrupts: Option<Cursor>,
) -> AgentDiscovery<Cursor> {
    if queued == 0 {
        AgentDiscovery::Ordinary(ordinary)
    } else {
        AgentDiscovery::Interrupts(interrupts)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentDiscoveryAdvance<Cursor> {
    InterruptOnly(Option<Cursor>),
    Ordinary(Option<Cursor>, bool),
}

// Rule — Every successful page advances the interrupt cursor. Only an ordinary scan can advance its cursor and mark an empty first page.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures agent_discovery_advance_rule(interrupt_only, &previous, &received, page_items, &update)))]
pub fn agent_discovery_advance<Cursor, Previous>(
    interrupt_only: bool,
    previous: Option<Previous>,
    received: Option<Cursor>,
    page_items: usize,
) -> AgentDiscoveryAdvance<Cursor> {
    if interrupt_only {
        AgentDiscoveryAdvance::InterruptOnly(received)
    } else {
        let empty_first_page = previous.is_none() && received.is_none() && page_items == 0;
        AgentDiscoveryAdvance::Ordinary(received, empty_first_page)
    }
}

// Rule — A terminal observation only invalidates backoff for its own exact waiting Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(wake => ensures agent_terminal_wake_rule(terminal, waiting, wake)))]
pub fn agent_terminal_wake(terminal: &str, waiting: Option<&str>) -> bool {
    matches!(waiting, Some(agent) if terminal == agent)
}

// Rule — Remember a strictly positive retry only for an unwoken command and while the cache is below its cap.
#[cfg_attr(verus_keep_ghost, verus_spec(remember => ensures agent_remember_retry_rule(woken, delay_ns, count, limit, remember)))]
pub fn agent_remember_retry(woken: bool, delay_ns: u128, count: usize, limit: usize) -> bool {
    !woken && delay_ns > 0 && count < limit
}

// Rule — Without admission pacing, every normal tick reads. A paced normal tick reads until ordinary discovery reports empty.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures agent_normal_tick_rule(paced, empty, due)))]
pub fn agent_normal_tick(paced: bool, empty: bool) -> bool {
    !paced || !empty
}

// Rule — A paced empty discovery lane can run its fallback tick only when an ordinary wake may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures agent_idle_tick_rule(paced, empty, can_wake, due)))]
pub fn agent_idle_tick(paced: bool, empty: bool, can_wake: bool) -> bool {
    paced && empty && can_wake
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentExecutionRead<Delay> {
    Completed(Delay),
    Other,
    Terminated,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentReconciliationDelay<Delay> {
    Keep { delay: Delay, fold: bool },
    Calculate { terminated: bool },
    None,
}

// Rule — A completed command retains its exact delay and records a fold only when dispatched. Only failed dispatched work computes retry.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_reconciliation_delay_rule(&observed, dispatched, &action)))]
pub fn agent_reconciliation_delay<Delay>(
    observed: AgentExecutionRead<Delay>,
    dispatched: bool,
) -> AgentReconciliationDelay<Delay> {
    match observed {
        AgentExecutionRead::Completed(delay) => AgentReconciliationDelay::Keep {
            delay, fold: dispatched,
        },
        AgentExecutionRead::Terminated if dispatched => AgentReconciliationDelay::Calculate {
            terminated: true,
        },
        AgentExecutionRead::Other if dispatched => AgentReconciliationDelay::Calculate {
            terminated: false,
        },
        _ => AgentReconciliationDelay::None,
    }
}

// Rule — Read queued interrupts only when an ordinary read has room and is not already pending.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires agent_poll_one_interrupt_answer(active, limit, polling, queued_interrupt),
    ensures agent_ordinary_poll_with_rule(active, limit, polling, queued_interrupt, allowed)
))]
pub fn agent_ordinary_poll_with(
    active: usize,
    limit: usize,
    polling: bool,
    queued_interrupt: impl FnOnce() -> bool,
) -> bool {
    if polling || active >= limit {
        return false;
    }
    agent_ordinary_poll(active, limit, polling, queued_interrupt())
}

// Rule — Consult ordinary wake permission only for a paced lane whose discovery has emptied.
#[cfg_attr(verus_keep_ghost, verus_spec(due =>
    requires agent_idle_one_wake_answer(paced, empty, can_wake),
    ensures agent_idle_tick_with_rule(paced, empty, can_wake, due)
))]
pub fn agent_idle_tick_with(paced: bool, empty: bool, can_wake: impl FnOnce() -> bool) -> bool {
    if !paced || !empty {
        return false;
    }
    agent_idle_tick(paced, empty, can_wake())
}

// Rule — Read active interrupt count only when ordinary slots are full.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires agent_control_one_interrupt_count(active, limit, count),
    ensures agent_control_capacity_with_rule(active, limit, count, allowed)
))]
pub fn agent_control_capacity_with(
    active: usize,
    limit: usize,
    count: impl FnOnce() -> usize,
) -> bool {
    active < limit || count() < limit / 2
}

// Rule — An ordinary tick is skipped only when it is not due or a reached control pickup took precedence over a backlog.
#[cfg_attr(verus_keep_ghost, verus_spec(poll => ensures agent_ordinary_after_probe_rule(due, queued, probed, poll)))]
pub fn agent_ordinary_after_probe(due: bool, queued: usize, probed: Option<bool>) -> bool {
    due && !(queued != 0 && probed == Some(true))
}

// Rule — An installed or pending admission may wake ordinary work or proceed to a configured control wake.
#[cfg_attr(verus_keep_ghost, verus_spec(wake =>
    requires agent_one_admitted_wake_answer(admission, ordinary),
    ensures agent_wake_after_admission_rule(admission, ordinary, control, wake)
))]
pub fn agent_wake_after_admission(
    admission: bool, ordinary: impl FnOnce() -> bool, control: bool,
) -> bool {
    admission && (ordinary() || control)
}

// Rule — A dedicated pickup checks queue contents only with room, and pending task registration only if no interrupt is queued.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires agent_dedicated_pickup_answers(capacity, queued, pending),
    ensures agent_dedicated_pickup_rule(capacity, queued, pending, allowed)
))]
pub fn agent_dedicated_pickup(
    capacity: bool, queued: impl FnOnce() -> bool, pending: impl FnOnce() -> bool,
) -> bool {
    capacity && !queued() && !pending()
}

// Rule — A positive retained delay postpones a command. Otherwise admit exactly the command whose active ID was newly inserted.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    requires agent_start_slot_answer(remaining_ns, insert),
    ensures agent_start_slot_rule(remaining_ns, insert, start)
))]
pub fn agent_start_slot(remaining_ns: Option<u128>, insert: impl FnOnce() -> bool) -> bool {
    !matches!(remaining_ns, Some(remaining) if remaining != 0) && insert()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTaskClass {
    Other,
    Pickup,
    Interrupt,
}

// Rule — Count every registered task whose original class matches the requested class.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures agent_task_class_count_rule(tasks@, class, count)))]
pub fn agent_task_class_count(tasks: &[AgentTaskClass], class: AgentTaskClass) -> usize {
    let mut index = 0;
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant count <= index <= tasks.len(),
            count as nat == agent_task_classes(tasks@.take(index as int), class),
        decreases tasks.len() - index,
    ))]
    while index < tasks.len() {
        use AgentTaskClass::{Interrupt, Other, Pickup};
        let matches_class = matches!((tasks[index], class), (Other, Other) | (Pickup, Pickup) | (Interrupt, Interrupt));
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = tasks@.take(index as int + 1);
            assert(prefix.drop_last() =~= tasks@.take(index as int));
            assert(prefix.last() == tasks@[index as int]);
            reveal_with_fuel(agent_task_classes, 2);
            assert(matches_class == (tasks@[index as int] == class));
            assert(agent_task_classes(prefix, class) == agent_task_classes(tasks@.take(index as int), class)
                + if matches_class { 1nat } else { 0nat });
        }
        if matches_class {
            count += 1;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(tasks@.take(index as int) =~= tasks@);
    }
    count
}
