verus! {

pub open spec fn observation_release_subscriber_rule(
    live: Option<bool>,
    subscriber: Option<u64>,
    terminal: Option<Option<bool>>,
    result: SubscriberRelease,
) -> bool {
    let has_live_subscriber = live == Some(true) && subscriber is Some;
    match result {
        SubscriberRelease::Refused => !has_live_subscriber
            || terminal == Some(None) || terminal == Some(Some(true)),
        SubscriberRelease::Inspect(id) => live == Some(true) && subscriber == Some(id) && terminal is None,
        SubscriberRelease::Ready => has_live_subscriber && terminal == Some(Some(false)),
    }
}

pub open spec fn observation_snapshot_incarnation_rule<Agent>(
    observed: Option<(&str, &Agent)>,
    expected: &str,
    result: Result<&Agent, ObservationSnapshotFailure>,
) -> bool {
    match result {
        Ok(agent) => observed matches Some((created, original)) && created@ == expected@ && agent == original,
        Err(ObservationSnapshotFailure::Missing) => observed is None,
        Err(ObservationSnapshotFailure::Incarnation) =>
            observed matches Some((created, _)) && created@ != expected@,
    }
}

}
