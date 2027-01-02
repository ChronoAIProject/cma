verus! {

pub open spec fn usable_cold_observation_rule(observation: Option<ColdProviderObservation>, usable: bool) -> bool {
    usable <==> (observation matches Some(observed) && observed.observed && !observed.deleting)
}

pub open spec fn cold_target_active_rule(status: Option<WarmPoolStatus>, active: bool) -> bool {
    active <==> status == Some(WarmPoolStatus::Active)
}

pub open spec fn cold_activation_complete_rule(
    observation: Option<ColdProviderObservation>, status: Option<WarmPoolStatus>, complete: bool,
) -> bool {
    complete <==> (observation matches Some(provider) && provider.observed && !provider.deleting
        && status is Some && status.unwrap() is Active)
}

}
