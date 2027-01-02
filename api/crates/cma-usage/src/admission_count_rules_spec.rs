verus! {

pub open spec fn capacity_bound(limit: u32) -> int {
    if limit == 0 { 1int } else { limit as int }
}

pub open spec fn admission_count_bound_rule(limit: u32, bound: u64) -> bool {
    bound as int == capacity_bound(limit)
}

pub open spec fn admission_count_identity(observed: int, limit: u32, count: &CapacityCount) -> bool {
    &&& count.observed as int == observed
    &&& count.bound as int == capacity_bound(limit)
    &&& count.saturated <==> observed >= capacity_bound(limit)
}

pub open spec fn admission_capacity_count_rule(observed: u64, limit: u32, count: &CapacityCount) -> bool {
    admission_count_identity(observed as int, limit, count)
}

pub open spec fn admission_registration_count_rule(retained: Option<u64>, limit: u32, count: &CapacityCount) -> bool {
    let original = if let Some(value) = retained { value as int } else { 0int };
    let bound = capacity_bound(limit);
    admission_count_identity(if original >= bound { bound } else { original }, limit, count)
}

pub open spec fn admission_retained_count_rule(live: u64, pending: u64, limit: u32, count: &CapacityCount) -> bool {
    let total = live as int + pending as int;
    let bound = capacity_bound(limit);
    admission_count_identity(if total >= bound { bound } else { total }, limit, count)
}

pub open spec fn admission_read_plan_rule(
    ready: bool, registrations: Option<u32>, retained_homes: Option<u32>,
    active_sessions: Option<u32>, plan: Seq<CapacityRead>,
) -> bool {
    &&& plan.len() == 5
    &&& plan[0] is PendingFence
    &&& if ready { plan[1] is PendingCensus } else { plan[1] is Skip }
    &&& match plan[2] {
        CapacityRead::Registrations(limit) => registrations == Some(limit),
        CapacityRead::Skip => registrations.is_none(),
        _ => false,
    }
    &&& match plan[3] {
        CapacityRead::RetainedHomes(limit) => retained_homes == Some(limit),
        CapacityRead::Skip => retained_homes.is_none(),
        _ => false,
    }
    &&& match plan[4] {
        CapacityRead::ActiveSessions(limit) => active_sessions == Some(limit),
        CapacityRead::Skip => active_sessions.is_none(),
        _ => false,
    }
}

}
