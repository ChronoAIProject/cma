verus! {

pub open spec fn usable_cold_observation_rule(observation: Option<ColdProviderObservation>, usable: bool) -> bool {
    usable <==> (observation matches Some(observed) && observed.observed && !observed.deleting)
}

pub open spec fn cold_target_active_rule(status: Option<WarmPoolStatus>, active: bool) -> bool {
    active <==> status == Some(WarmPoolStatus::Active)
}

}
