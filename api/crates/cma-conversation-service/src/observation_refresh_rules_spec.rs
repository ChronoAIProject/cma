verus! {

pub open spec fn same_observation_token(original: ObservationToken, returned: ObservationToken) -> bool {
    original.0@ == returned.0@ && original.1@ == returned.1@
        && original.2@ == returned.2@ && original.3 == returned.3
}

pub open spec fn observation_refresh_rule(
    original: ObservationToken,
    returned: ObservationToken,
    window: Ordering,
    renewed: Option<bool>,
    result: &ObservationRefresh,
) -> bool {
    let eligible = same_observation_token(original, returned) && window is Less;
    match result {
        ObservationRefresh::Revoke => !eligible || renewed == Some(false),
        ObservationRefresh::Renew => eligible && renewed is None,
        ObservationRefresh::InspectSnapshot => eligible && renewed == Some(true),
    }
}


pub open spec fn observation_retained_lane_rule(
    original: ObservationToken,
    selected: ObservationToken,
    current: Option<bool>,
    result: ObservationLaneAdmission,
) -> bool {
    let exact = same_observation_token(original, selected);
    match result {
        ObservationLaneAdmission::Refused => !exact || current == Some(false),
        ObservationLaneAdmission::InspectCurrent => exact && current is None,
        ObservationLaneAdmission::Current => exact && current == Some(true),
    }
}

#[verifier::prophetic]
pub open spec fn refresh_input_remaining<I: Iterator>(input: &I) -> Seq<I::Item> {
    vstd::std_specs::iter::IteratorSpec::remaining(input)
}

#[verifier::prophetic]
pub open spec fn refresh_subscriber_answers<'a, Subscriber: 'a, F: Fn(&'a Subscriber) -> bool>(
    subscribers: Seq<&'a Subscriber>, active: F,
) -> bool {
    &&& forall |i: int| 0 <= i < subscribers.len() ==> #[trigger] active.requires((subscribers[i],))
    &&& forall |i: int| 0 <= i < subscribers.len() ==>
        (#[trigger] active.ensures((subscribers[i],), true) <==> !active.ensures((subscribers[i],), false))
}

#[verifier::prophetic]
pub open spec fn has_live_subscriber<'a, Subscriber: 'a, F: Fn(&'a Subscriber) -> bool>(
    subscribers: Seq<&'a Subscriber>, active: F,
) -> bool {
    exists |i: int| 0 <= i < subscribers.len() && #[trigger] active.ensures((subscribers[i],), true)
}

#[verifier::prophetic]
pub open spec fn refresh_hint_answer<H: FnOnce() -> bool>(hinted: H) -> bool {
    &&& hinted.requires(())
    &&& (hinted.ensures((), true) <==> !hinted.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn observation_refresh_lane_rule<'a, Subscriber: 'a, F: Fn(&'a Subscriber) -> bool, H: FnOnce() -> bool>(
    subscribers: Seq<&'a Subscriber>, active: F, hint_only: bool, hinted: H, selected: bool,
) -> bool {
    if selected {
        has_live_subscriber(subscribers, active) && (!hint_only || hinted.ensures((), true))
    } else {
        !has_live_subscriber(subscribers, active) || (hint_only && hinted.ensures((), false))
    }
}


pub open spec fn observation_refresh_snapshot_rule<Snapshot, Error>(
    observed: &Option<Result<Snapshot, Error>>,
    unavailable: Option<bool>,
    action: &ObservationRefreshSnapshot<Snapshot, Error>,
) -> bool {
    match action {
        ObservationRefreshSnapshot::Skip => observed is None,
        ObservationRefreshSnapshot::InspectError(error) =>
            unavailable is None && (observed matches Some(Err(original)) && error == original),
        ObservationRefreshSnapshot::Revoke =>
            unavailable == Some(true) && observed matches Some(Err(_)),
        ObservationRefreshSnapshot::Deliver(snapshot) =>
            observed matches Some(original) && snapshot == original
                && (original is Ok || unavailable == Some(false)),
    }
}

pub open spec fn observation_refresh_publication_rule<Header, Error>(
    terminal: bool,
    notice: Option<&Result<Header, Error>>,
    action: &ObservationRefreshPublication<Header, Error>,
) -> bool {
    match action {
        ObservationRefreshPublication::Keep => terminal,
        ObservationRefreshPublication::End => !terminal && notice is None,
        ObservationRefreshPublication::Publish(ends, original) =>
            !terminal && (notice matches Some(current) && original == current && ends == (current is Err)),
    }
}


pub open spec fn observation_refresh_cycle_rule(
    wake: ObservationRefreshWake,
    cycle: &ObservationRefreshCycle,
) -> bool {
    cycle.hinted_only == (wake is Hint) && cycle.reset_interval == (wake is Timer)
}

pub open spec fn observation_refresh_membership_rule<Error>(
    observed: &Option<Result<(), Error>>,
    action: &ObservationRefreshMembership<Error>,
) -> bool {
    match action {
        ObservationRefreshMembership::Skip => observed is None,
        ObservationRefreshMembership::Refuse(error) =>
            observed matches Some(Err(original)) && error == original,
        ObservationRefreshMembership::Inspect => observed matches Some(Ok(())),
    }
}


pub open spec fn observation_refresh_member_rule<Authorization>(
    terminal: bool,
    id: u64,
    authorization: &Authorization,
    selected: Option<(u64, &Authorization)>,
) -> bool {
    match selected {
        Some((actual_id, actual)) => !terminal && actual_id == id && actual == authorization,
        None => terminal,
    }
}


#[verifier::prophetic]
pub open spec fn observation_selected_lane<'a, Lane: 'a, Authority, F: Fn(&'a Lane) -> Option<Authority>>(
    lane: &'a Lane, select: F,
) -> Option<Authority> {
    choose |answer: Option<Authority>| select.ensures((lane,), answer)
}

#[verifier::prophetic]
pub open spec fn observation_refresh_collect_answers<'a, Lane: 'a, Authority, F: Fn(&'a Lane) -> Option<Authority>>(
    lanes: Seq<&'a Lane>, select: F,
) -> bool {
    &&& forall |i: int| 0 <= i < lanes.len() ==> #[trigger] select.requires((lanes[i],))
    &&& forall |i: int| 0 <= i < lanes.len() ==>
        select.ensures((lanes[i],), #[trigger] observation_selected_lane(lanes[i], select))
    &&& forall |i: int, answer: Option<Authority>| 0 <= i < lanes.len() &&
        #[trigger] select.ensures((lanes[i],), answer) ==>
        answer == observation_selected_lane(lanes[i], select)
}

#[verifier::prophetic]
pub open spec fn observation_refresh_prefix<'a, Lane: 'a, Authority, F: Fn(&'a Lane) -> Option<Authority>>(
    lanes: Seq<&'a Lane>, select: F, n: nat,
) -> Seq<Authority>
    decreases n
{
    if n == 0 {
        Seq::empty()
    } else {
        let before = observation_refresh_prefix(lanes, select, (n - 1) as nat);
        match observation_selected_lane(lanes[n as int - 1], select) {
            Some(authority) => before.push(authority),
            None => before,
        }
    }
}

#[verifier::prophetic]
pub open spec fn observation_refresh_collect_rule<'a, Lane: 'a, Authority, F: Fn(&'a Lane) -> Option<Authority>>(
    lanes: Seq<&'a Lane>, select: F, out: Seq<Authority>,
) -> bool {
    out == observation_refresh_prefix(lanes, select, lanes.len())
}

}
