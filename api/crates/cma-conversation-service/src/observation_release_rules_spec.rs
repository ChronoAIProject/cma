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

pub open spec fn observation_release_failure_rule<Error>(
    terminal: bool,
    observed: Option<Option<&Error>>,
    result: ReleaseFailure<'_, Error>,
) -> bool {
    match result {
        ReleaseFailure::InspectRetained => terminal && observed is None,
        ReleaseFailure::ReplyRetained(error) => terminal && observed == Some(Some(error)),
        ReleaseFailure::PublishCurrent => !terminal || observed == Some(None),
    }
}

pub open spec fn observation_release_wait_rule(
    subscribers: usize, queued: usize, limit: usize, wait: bool,
) -> bool {
    wait <==> subscribers >= 2 && queued < limit
}


pub open spec fn observation_fence_step_rule(
    ready: bool,
    submitted: Option<bool>,
    step: ObservationFenceStep,
) -> bool {
    match step {
        ObservationFenceStep::Refuse => !ready || submitted == Some(false),
        ObservationFenceStep::Submit => ready && submitted is None,
        ObservationFenceStep::Receive => ready && submitted == Some(true),
    }
}

pub open spec fn observation_release_receive_rule<Request, Timeout>(
    observed: &Result<Option<Request>, Timeout>,
    request: &Option<Request>,
) -> bool {
    match request {
        Some(request) => observed matches Ok(Some(received)) && received == request,
        None => !(observed matches Ok(Some(_))),
    }
}

pub open spec fn observation_release_dispatch_rule<Error>(
    closed: bool,
    membership: &Result<(), Error>,
    action: &ObservationReleaseDispatch<Error>,
) -> bool {
    match action {
        ObservationReleaseDispatch::Closed => closed,
        ObservationReleaseDispatch::MembershipError(error) =>
            !closed && (membership matches Err(original) && original == error),
        ObservationReleaseDispatch::Inspect => !closed && membership is Ok,
    }
}


pub open spec fn observation_release_fact_rule<Fact, Error>(
    selected: Option<&Result<Fact, Error>>,
    result: &Result<&Fact, ObservationReleaseFactError<Error>>,
) -> bool {
    match result {
        Ok(fact) => selected matches Some(Ok(original)) && fact == original,
        Err(ObservationReleaseFactError::Read(error)) =>
            selected matches Some(Err(original)) && error == original,
        Err(ObservationReleaseFactError::Missing) => selected is None,
    }
}

}
