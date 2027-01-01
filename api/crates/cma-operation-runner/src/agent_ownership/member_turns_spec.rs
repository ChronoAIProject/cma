verus! {

pub open spec fn waiter_live_result(remaining_ns: i128, live: bool) -> bool {
    live <==> remaining_ns > 0
}

pub open spec fn next_ticket_result(
    waiting: &WaitingTickets, turns: &TurnState, next: Option<u64>,
) -> bool {
    let capped = waiting.normal is Some && turns.priority_turns >= MAX_CONSECUTIVE_PRIORITY_TURNS;
    let due = if turns.interrupt_due { waiting.interrupt } else { waiting.maintenance };
    let other = if turns.interrupt_due { waiting.maintenance } else { waiting.interrupt };
    &&& (capped ==> next == waiting.normal)
    &&& (!capped && due is Some ==> next == due)
    &&& (!capped && due is None && other is Some ==> next == other)
    &&& (due is None && other is None ==> next == waiting.normal)
    &&& (next is None <==> waiting.normal is None && waiting.maintenance is None && waiting.interrupt is None)
}

pub open spec fn ticket_after_result(ticket: u64, next: u64) -> bool {
    &&& (ticket < u64::MAX ==> next == ticket + 1)
    &&& (ticket == u64::MAX ==> next == 0)
}

pub open spec fn member_free_result(held: bool, free: bool) -> bool {
    free <==> !held
}

pub open spec fn turn_available_result(held: bool, next: Option<u64>, ticket: u64, taken: bool) -> bool {
    taken <==> !held && next == Some(ticket)
}

pub open spec fn turn_state_result(
    priority: Option<Priority>, interrupts_waiting: usize, normals_waiting: usize,
    priority_turns: usize, next: TurnState,
) -> bool {
    let counted = priority is Some && normals_waiting > 0;
    &&& (next.interrupt_due <==> priority == Some(Priority::Maintenance) && interrupts_waiting > 0)
    &&& (!counted ==> next.priority_turns == 0)
    &&& (counted && priority_turns < usize::MAX ==> next.priority_turns == priority_turns + 1)
    &&& (counted && priority_turns == usize::MAX ==> next.priority_turns == usize::MAX)
}

pub open spec fn departure_wakes_result(
    held: bool, remaining_ns: i128, next: Option<u64>, ticket: u64, wakes: bool,
) -> bool {
    wakes <==> !held && (remaining_ns <= 0 || next == Some(ticket))
}

pub open spec fn write_priority_result(operation: &str, priority: Option<Priority>) -> bool {
    let upkeep = operation@ == "heartbeat"@ || operation@ == "drain"@ || operation@ == "renew"@
        || operation@ == "renew_batch"@ || operation@ == "renew_lifecycle"@;
    let interrupt = operation@ == "agent_interrupt"@;
    &&& (upkeep ==> priority == Some(Priority::Maintenance))
    &&& (!upkeep && interrupt ==> priority == Some(Priority::Interrupt))
    &&& (!upkeep && !interrupt ==> priority is None)
}

pub open spec fn heartbeat_lane_result(operation: &str, member: &str, local: &str, separate: bool) -> bool {
    separate <==> operation@ == "heartbeat"@ && member@ == local@
}

pub open spec fn lanes_full_result(lanes: usize, full: bool) -> bool {
    full <==> lanes >= MAX_CACHED_MEMBER_LANES
}

pub open spec fn lane_kept_result(member: &str, local: &str, holders: usize, kept: bool) -> bool {
    kept <==> member@ == local@ || holders > 1
}

pub open spec fn member_named_result(member: &str, named: bool) -> bool {
    named <==> member@.len() > 0
}

pub open spec fn named_member_filter<'a>() -> spec_fn(&'a str) -> bool {
    |member: &'a str| member@.len() > 0
}

pub open spec fn named_members_result<'a>(members: &[&'a str], names: &Vec<&'a str>) -> bool {
    names@ == members@.filter(named_member_filter())
}

pub open spec fn member_permit_result(member: &str, admitted: Option<&str>, needed: bool) -> bool {
    needed <==> member@.len() > 0 && admitted is Some
}

pub open spec fn local_member_result(member: &str, admitted: Option<&str>, local: bool) -> bool {
    local <==> member@.len() > 0 && (admitted matches Some(own) && own@ == member@)
}

pub open spec fn timing_recorded_result(enabled: bool, recorded: bool) -> bool {
    recorded <==> enabled
}

pub open spec fn admission_end_result(
    acquired_after_ns: Option<u128>, remaining_ns: i128, end: AdmissionEnd,
) -> bool {
    &&& (end is Released <==> acquired_after_ns is Some)
    &&& (end is QueueDeadline <==> acquired_after_ns is None && remaining_ns <= 0)
}

}
