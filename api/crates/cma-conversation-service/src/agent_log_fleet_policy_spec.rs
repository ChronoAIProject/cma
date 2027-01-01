verus! {

pub open spec fn fleet_bucket_selected_rule(prefix: u64, percent: u8, selected: bool) -> bool {
    selected <==> (prefix as int) % 100 < percent as int
}

pub open spec fn fleet_in_cooldown_rule(remaining_ns: Option<u128>, hold: bool) -> bool {
    hold <==> (remaining_ns matches Some(duration) && duration != 0)
}

pub open spec fn fleet_insertion_evicts_rule(
    already_present: bool, count: usize, limit: usize, evict: bool,
) -> bool {
    evict <==> count >= limit && !already_present
}

pub open spec fn fleet_preparation_rule<Error, Timeout>(
    observed: &Result<Result<FleetPrepared, Error>, Timeout>, outcome: FleetPreparation,
) -> bool {
    match outcome {
        FleetPreparation::Success(retained) => observed matches Ok(Ok(prepared)) && retained == prepared,
        FleetPreparation::Failed => !(observed matches Ok(Ok(_))),
    }
}

pub open spec fn fleet_snapshot_rule(
    observed: &Option<(AgentStatus, bool)>, next: &FleetSnapshot,
) -> bool {
    match next {
        FleetSnapshot::Missing => observed is None,
        FleetSnapshot::Deleted => observed matches Some((AgentStatus::Deleted, _)),
        FleetSnapshot::Trusted =>
            observed matches Some((status, true)) && !(status is Deleted),
        FleetSnapshot::NeedsPreparation =>
            observed matches Some((status, false)) && !(status is Deleted),
    }
}

pub open spec fn fleet_percentage_rule(percent: u8, stage: FleetPercentage) -> bool {
    match stage {
        FleetPercentage::Disabled => percent == 0,
        FleetPercentage::Enabled => 0 < percent <= 100,
        FleetPercentage::Invalid => percent > 100,
    }
}

#[verifier::prophetic]
pub open spec fn fleet_read_one_selection<R: FnOnce() -> bool>(explicit: bool, select: R) -> bool {
    !explicit ==> select.requires(()) && select.ensures((), true) != select.ensures((), false)
}

#[verifier::prophetic]
pub open spec fn fleet_log_enabled_rule<R: FnOnce() -> bool>(
    explicit: bool, select: R, enabled: bool,
) -> bool {
    if explicit {
        enabled
    } else {
        select.ensures((), enabled)
    }
}
}
