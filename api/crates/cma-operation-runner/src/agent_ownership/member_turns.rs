//! Order the local writes that contend on one Manager member document.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("member_turns_spec.rs");

/// Cap consecutive priority turns while normal waiters are queued so sustained
/// overlapping renewals cannot starve StartAgent, Release, or rollback writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CONSECUTIVE_PRIORITY_TURNS: usize = 2;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CACHED_MEMBER_LANES: usize = 64;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Maintenance,
    Interrupt,
}

/// The first live ticket of each class of waiting writers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitingTickets {
    pub normal: Option<u64>,
    pub maintenance: Option<u64>,
    pub interrupt: Option<u64>,
}

/// The fairness state that a granted turn leaves for the next one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnState {
    pub interrupt_due: bool,
    pub priority_turns: usize,
}

/// How an admission ended, for its diagnostic record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionEnd {
    Released,
    QueueDeadline,
    QueueCancelled,
}

/// Rule — A waiter is live only strictly before its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures waiter_live_result(remaining_ns, live)))]
pub fn waiter_is_live(remaining_ns: i128) -> bool {
    remaining_ns > 0
}

/// Rule — A normal writer goes next once the priority cap is reached. Before that the due priority class goes first, then the other one, then the normal writer.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_ticket_result(waiting, turns, next)))]
pub fn next_ticket(waiting: &WaitingTickets, turns: &TurnState) -> Option<u64> {
    if waiting.normal.is_some() && turns.priority_turns >= MAX_CONSECUTIVE_PRIORITY_TURNS {
        return waiting.normal;
    }
    let (first, second) = if turns.interrupt_due {
        (waiting.interrupt, waiting.maintenance)
    } else {
        (waiting.maintenance, waiting.interrupt)
    };
    if first.is_some() {
        first
    } else if second.is_some() {
        second
    } else {
        waiting.normal
    }
}

/// Rule — Arrival numbers rise by one and restart at zero after the largest number.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures ticket_after_result(ticket, next)))]
pub fn ticket_after(ticket: u64) -> u64 {
    match ticket.checked_add(1) {
        Some(next) => next,
        None => 0,
    }
}

/// Rule — The next ticket is looked up only while nobody holds the member.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures member_free_result(held, free)))]
pub fn member_is_free(held: bool) -> bool {
    !held
}

/// Rule — A waiter takes its turn only when nobody holds the member and its own ticket is next.
#[cfg_attr(verus_keep_ghost, verus_spec(taken => ensures turn_available_result(held, next, ticket, taken)))]
pub fn turn_is_available(held: bool, next: Option<u64>, ticket: u64) -> bool {
    match next {
        Some(next) => !held && next == ticket,
        None => false,
    }
}

/// Rule — A maintenance turn makes a waiting interrupt due. Only a priority turn taken ahead of a normal writer counts towards the cap.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures turn_state_result(priority, interrupts_waiting, normals_waiting, priority_turns, next)))]
pub fn turn_state_after(
    priority: Option<Priority>,
    interrupts_waiting: usize,
    normals_waiting: usize,
    priority_turns: usize,
) -> TurnState {
    let interrupt_due = matches!(priority, Some(Priority::Maintenance)) && interrupts_waiting > 0;
    let priority_turns = if priority.is_none() || normals_waiting == 0 {
        0
    } else if priority_turns < usize::MAX {
        priority_turns + 1
    } else {
        priority_turns
    };
    TurnState {
        interrupt_due,
        priority_turns,
    }
}

/// Rule — A departing waiter wakes the next one only if the member is free and it was selected itself or its deadline has passed.
#[cfg_attr(verus_keep_ghost, verus_spec(wakes => ensures departure_wakes_result(held, remaining_ns, next, ticket, wakes)))]
pub fn departure_wakes_next(
    held: bool,
    remaining_ns: i128,
    next: Option<u64>,
    ticket: u64,
) -> bool {
    let selected = match next {
        Some(next) => next == ticket,
        None => false,
    };
    !held && (remaining_ns <= 0 || selected)
}

/// Rule — Lease upkeep and drain writes are maintenance, an Agent interrupt has its own class, and every other write waits in order.
#[cfg_attr(verus_keep_ghost, verus_spec(priority => ensures write_priority_result(operation, priority)))]
pub fn write_priority(operation: &str) -> Option<Priority> {
    if operation == "heartbeat"
        || operation == "drain"
        || operation == "renew"
        || operation == "renew_batch"
        || operation == "renew_lifecycle"
    {
        Some(Priority::Maintenance)
    } else if operation == "agent_interrupt" {
        Some(Priority::Interrupt)
    } else {
        None
    }
}

/// Rule — Only the heartbeat of the local member waits in the separate heartbeat lane.
#[cfg_attr(verus_keep_ghost, verus_spec(separate => ensures heartbeat_lane_result(operation, member, local, separate)))]
pub fn uses_heartbeat_lane(operation: &str, member: &str, local: &str) -> bool {
    operation == "heartbeat" && member == local
}

/// Rule — A new lane first clears idle ones when the cache is full.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures lanes_full_result(lanes, full)))]
pub fn lanes_are_full(lanes: usize) -> bool {
    lanes >= MAX_CACHED_MEMBER_LANES
}

/// Rule — Clearing keeps the local member's lane and every lane that somebody else still holds.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures lane_kept_result(member, local, holders, kept)))]
pub fn lane_is_kept(member: &str, local: &str, holders: usize) -> bool {
    member == local || holders > 1
}

/// Rule — Only a named member needs admission.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures member_named_result(member, named)))]
pub fn member_is_named(member: &str) -> bool {
    !member.is_empty()
}

/// Rule — Keep every named member in input order, including repeats, before the queue sorts and deduplicates them.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures named_members_result(members, &names)))]
pub fn named_members<'a>(members: &[&'a str]) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= members.len(),
            names@ == members@.take(index as int).filter(named_member_filter()),
        decreases members.len() - index,
    ))]
    while index < members.len() {
        let member = members[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prior = members@.take(index as int);
            assert(members@.take(index as int + 1) =~= prior.push(member));
            prior.lemma_filter_push(member, named_member_filter());
        }
        if !member.is_empty() {
            names.push(member);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(members@.take(index as int) =~= members@); }
    names
}

/// Rule — A write waits for a permit only if admission is enabled and the write names a member.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures member_permit_result(member, admitted, needed)))]
pub fn member_needs_permit(member: &str, admitted: Option<&str>) -> bool {
    match admitted {
        Some(_) => !member.is_empty(),
        None => false,
    }
}

/// Rule — An effect is local only for a named member that is this process's own admitted member.
#[cfg_attr(verus_keep_ghost, verus_spec(local => ensures local_member_result(member, admitted, local)))]
pub fn member_is_local(member: &str, admitted: Option<&str>) -> bool {
    match admitted {
        Some(admitted) => !member.is_empty() && admitted == member,
        None => false,
    }
}

/// Rule — An admission gets a timing record only while the subscriber takes debug records of member writes.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures timing_recorded_result(enabled, recorded)))]
pub fn timing_is_recorded(enabled: bool) -> bool {
    enabled
}

/// Rule — An acquired admission was released. One that was never acquired reached its deadline or was cancelled before it.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures admission_end_result(acquired_after_ns, remaining_ns, end)))]
pub fn admission_end(acquired_after_ns: Option<u128>, remaining_ns: i128) -> AdmissionEnd {
    match acquired_after_ns {
        Some(_) => AdmissionEnd::Released,
        None if remaining_ns > 0 => AdmissionEnd::QueueCancelled,
        None => AdmissionEnd::QueueDeadline,
    }
}
