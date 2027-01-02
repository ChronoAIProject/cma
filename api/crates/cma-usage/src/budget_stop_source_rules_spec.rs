verus! {
pub open spec fn platform_stop_hint_rule(hint: Option<bool>, enabled: bool) -> bool {
    enabled == (hint != Some(false))
}

pub open spec fn platform_stop_seed_rule<P, E>(
    read: Result<Option<Option<P>>, E>, update: Option<bool>,
) -> bool {
    match read {
        Ok(Some(Some(_))) => update == Some(true),
        Ok(_) => update == Some(false),
        Err(_) => update.is_none(),
    }
}

pub open spec fn platform_stop_cache_key_rule<T>(
    cached: Option<(&str, &T)>, key: &str, selected: Option<&T>,
) -> bool {
    match cached {
        Some((period, value)) if period@ == key@ => selected == Some(value),
        _ => selected.is_none(),
    }
}

pub open spec fn platform_stop_cache_age_rule(age_seconds: u64, closed: bool, stop: Option<bool>) -> bool {
    &&& stop.is_none() == (age_seconds >= 5)
    &&& (stop.is_some() ==> stop.unwrap() == closed)
}

pub open spec fn budget_stop_active_turn_rule(
    retained_generation: Option<u64>, requested_generation: u64, active_turn: Option<u64>,
    turn: Option<u64>,
) -> bool {
    &&& (retained_generation == Some(requested_generation) ==> turn == active_turn)
    &&& (retained_generation != Some(requested_generation) ==> turn.is_none())
}

pub open spec fn budget_stop_parent_rule(
    parent: StopParentEvidence<'_>, agent: &str, owner: &str, turn: u64, allowed: bool,
) -> bool {
    allowed == (parent.agent@ == agent@ && parent.owner@ == owner@
        && parent.turn == Some(turn) && !parent.settled)
}

pub open spec fn budget_stop_owner_exhausted_rule(spent: u64, reserved: u64, limit: u64, exhausted: bool) -> bool {
    exhausted == (spent as int + reserved as int > limit as int)
}

pub open spec fn platform_stop_noted_rule(enabled: bool, noted: Option<bool>) -> bool {
    noted == Some(enabled)
}

pub open spec fn budget_stop_missing_parent_rule<P>(policy: Option<&P>, reason: Option<BudgetError>) -> bool {
    &&& reason.is_none() == policy.is_none()
    &&& (reason.is_some() ==> reason.unwrap() is Unavailable)
}

pub open spec fn budget_stop_root_closed_rule(root: Option<&[Closure]>, closed: bool) -> bool {
    match root {
        None => !closed,
        Some(closures) =>
            closed == (exists |i: int| 0 <= i < closures@.len() && (#[trigger] closures@[i].reason is SpendStop)),
    }
}

pub open spec fn budget_stop_receipt_key_rule(agent: &str, turn: &str, key: Seq<char>) -> bool {
    key =~= "stop:"@ + agent@ + seq![':'] + turn@
}

pub open spec fn budget_stop_settings_fields_rule<P, O>(
    platform: Option<P>, owner: Option<O>, settings: &BudgetStopSettingsFields<P, O>,
) -> bool {
    settings.platform == platform && settings.owner == owner
}

pub open spec fn budget_stop_agent_fields_rule<I, O>(
    id: I, owner: O, runtime_generation: Option<u64>, active_turn: Option<u64>,
    agent: &BudgetStopAgentFields<I, O>,
) -> bool {
    &&& agent.id == id
    &&& agent.owner == owner
    &&& agent.runtime_generation == runtime_generation
    &&& agent.active_turn == active_turn
}

pub open spec fn platform_stop_cache_entry_rule<T>(
    period_key: String, closed: bool, read_at: T, entry: &PlatformStopCacheEntry<T>,
) -> bool {
    &&& entry.period_key@ == period_key@
    &&& entry.closed == closed
    &&& entry.read_at == read_at
}

}
