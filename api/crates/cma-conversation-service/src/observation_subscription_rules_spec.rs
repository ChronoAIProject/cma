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


pub open spec fn observation_subscription_current_rule(
    notice_error: bool,
    lost: Option<bool>,
    result: SubscriptionCurrent,
) -> bool {
    match result {
        SubscriptionCurrent::Ended => notice_error || lost == Some(true),
        SubscriptionCurrent::InspectCustody => !notice_error && lost is None,
        SubscriptionCurrent::Current => !notice_error && lost == Some(false),
    }
}

pub open spec fn observation_subscription_custody_rule(
    live: bool,
    ready: Option<bool>,
    unavailable: Option<bool>,
    result: SubscriptionCustody,
) -> bool {
    match result {
        SubscriptionCustody::Lost => !live || ready == Some(false)
            || (ready == Some(true) && unavailable == Some(true)),
        SubscriptionCustody::InspectStore => live && ready is None,
        SubscriptionCustody::InspectNotice => live && ready == Some(true) && unavailable is None,
        SubscriptionCustody::Held => live && ready == Some(true) && unavailable == Some(false),
    }
}

pub open spec fn observation_routed_agent_rule<Agent>(
    live: bool, agent: &Agent, routed: Option<&Agent>,
) -> bool {
    match routed {
        Some(actual) => live && actual == agent,
        None => !live,
    }
}

pub open spec fn observation_notice_rule<Header, Error>(
    current: bool, observed: &Option<Option<Result<Header, Error>>>,
    step: &ObservationNotice<Header, Error>,
) -> bool {
    match step {
        ObservationNotice::Ended => !current || observed matches Some(None),
        ObservationNotice::Inspect => current && observed is None,
        ObservationNotice::Deliver(notice) => current
            && (observed matches Some(Some(original)) && notice == original),
    }
}


pub open spec fn observation_lane_retirement_rule(
    observed: ObservationLaneRetirement,
    retire: bool,
) -> bool {
    let eligible = match observed {
        ObservationLaneRetirement::Replace(current) => current == Some(false),
        ObservationLaneRetirement::Released(remaining) => remaining == Some(0),
    };
    retire == eligible
}

pub open spec fn observation_subscriber_count_rule(
    total: usize,
    change: ObservationSubscriberChange,
    next: Option<usize>,
) -> bool {
    let balance = match change {
        ObservationSubscriberChange::Added => total as int + 1,
        ObservationSubscriberChange::Removed(removed) => total as int - removed as int,
    };
    match next {
        Some(next) => next as int == balance,
        None => balance < 0 || balance > usize::MAX,
    }
}

pub open spec fn observation_lane_hint_rule<Agent>(
    retained: bool,
    agent: &Agent,
    hint: Option<&Agent>,
) -> bool {
    match hint {
        Some(hinted) => retained && hinted == agent,
        None => !retained,
    }
}


pub open spec fn observation_abort_hint_rule<Task>(
    observed: Option<&Task>, action: &ObservationAbortHint<Task>,
) -> bool {
    match action {
        ObservationAbortHint::NoTask => observed is None,
        ObservationAbortHint::Abort(action) => observed == Some(*action),
    }
}

}
