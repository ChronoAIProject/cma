verus! {

pub open spec fn source_index_ready_rule(pending: usize, ready: bool) -> bool {
    ready == (pending == 0)
}

pub open spec fn source_index_plan_rule<T>(observed: Option<(T, bool)>, plan: SourceIndexPlan<T>) -> bool {
    match plan {
        SourceIndexPlan::Inspect => observed is None,
        SourceIndexPlan::Qualify(cache) => observed == Some((cache, false)),
        SourceIndexPlan::Qualified(cache) => observed == Some((cache, true)),
    }
}

pub open spec fn source_index_refresh_rule<T>(
    plan: SourceIndexPlan<T>, command_error: bool, refresh: Option<T>,
) -> bool {
    (refresh is Some) == (command_error && plan is Qualified)
        && (refresh matches Some(cache) ==> plan == SourceIndexPlan::Qualified(cache))
}

pub open spec fn source_probe_charge_rule<T>(row: Option<T>, charge: SourceProbeCharge<T>) -> bool {
    match charge {
        SourceProbeCharge::Document(document) => row == Some(document),
        SourceProbeCharge::Empty(bytes) => row is None && bytes == 5,
    }
}

pub open spec fn source_outside_rule(found: bool, result: Result<(), OutsideSourceRange>) -> bool {
    (result == Err(OutsideSourceRange) && found) || (result == Ok(()) && !found)
}

pub open spec fn source_range_plan_rule(malformed: bool, prefetched: Option<bool>, plan: SourceRangePlan) -> bool {
    match plan {
        SourceRangePlan::ReadOutside => !malformed && prefetched is None,
        SourceRangePlan::Malformed => malformed,
        SourceRangePlan::Prefetched(found) => !malformed && prefetched == Some(found),
    }
}

}
