// The exact choices of one worker publication write.

verus! {

pub open spec fn published_log_rule<T>(
    staged: Option<T>,
    segmented: bool,
    log: PublishedLog<T>,
) -> bool {
    match staged {
        Some(staged) => log == PublishedLog::Adopted(staged),
        None => if segmented { log is Segmented } else { log is Legacy },
    }
}

pub open spec fn interrupted_turn_rule(first: Option<CapacityLog<'_>>, interrupts: bool) -> bool {
    interrupts <==> (first matches Some(entry) && entry is TurnInterrupted)
}

pub open spec fn write_lease_rule(
    interrupts: bool,
    current: AgentStatus,
    effect_free: bool,
    lease: Option<LiveLease>,
) -> bool {
    if effect_free {
        lease == Some(LiveLease::Work)
    } else if current is Restarting {
        lease == Some(LiveLease::Restart)
    } else if interrupts {
        lease == Some(LiveLease::Work)
    } else {
        lease is None
    }
}

pub open spec fn delete_reserve_rule(full: bool, allowed: bool, uses: bool) -> bool {
    uses <==> full && allowed
}

pub open spec fn startup_space_rule(next: AgentStatus, space: AppendCapacity) -> bool {
    if next is Failed { space is StopOrFailure } else { space is Normal }
}

} // verus!
