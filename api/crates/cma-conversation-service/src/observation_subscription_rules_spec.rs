verus! {

pub open spec fn observation_subscription_scope_rule(
    live: Option<bool>,
    held_agent: &str,
    held_created: &str,
    requested_agent: &str,
    requested_created: Option<Option<&str>>,
    scope: SubscriptionScope,
) -> bool {
    let same_live_agent = live == Some(true) && held_agent@ == requested_agent@;
    let exact_incarnation = requested_created matches Some(Some(created))
        && created@ == held_created@;
    match scope {
        SubscriptionScope::Refused => !same_live_agent
            || (requested_created is Some && !exact_incarnation),
        SubscriptionScope::InspectIncarnation => same_live_agent && requested_created is None,
        SubscriptionScope::Allowed => same_live_agent && exact_incarnation,
    }
}

pub open spec fn observation_subscription_slot_rule(
    subscribers: usize,
    lane: Option<(bool, usize)>,
    last_id: u64,
    slot: SubscriptionSlot,
) -> bool {
    let has_subscriber_space = subscribers < MAX_OBSERVERS;
    let has_lane = lane matches Some((present, agents)) && (present || agents < MAX_OBSERVED_AGENTS);
    match slot {
        SubscriptionSlot::Refused => !has_subscriber_space
            || (lane is Some && (!has_lane || last_id == u64::MAX)),
        SubscriptionSlot::InspectLane => has_subscriber_space && lane is None,
        SubscriptionSlot::Allocated(id) => has_subscriber_space && has_lane
            && id as int == last_id as int + 1,
    }
}

}
