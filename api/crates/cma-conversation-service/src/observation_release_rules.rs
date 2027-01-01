//! Admission for a named Observation subscriber and its refreshed snapshot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_release_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriberRelease {
    Refused,
    Inspect(u64),
    Ready,
}

// Rule — Only a live lane may inspect its named subscriber, and only a nonterminal subscriber may release.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_release_subscriber_rule(live, subscriber, terminal, result)
))]
pub fn observation_release_subscriber(
    live: Option<bool>,
    subscriber: Option<u64>,
    terminal: Option<Option<bool>>,
) -> SubscriberRelease {
    let (Some(true), Some(id)) = (live, subscriber) else {
        return SubscriberRelease::Refused;
    };
    match terminal {
        None => SubscriberRelease::Inspect(id),
        Some(Some(false)) => SubscriberRelease::Ready,
        Some(_) => SubscriberRelease::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationSnapshotFailure {
    Missing,
    Incarnation,
}

// Rule — The exact Agent payload is available only from a snapshot with the claimed creation stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_snapshot_incarnation_rule(observed, expected, result)
))]
pub fn observation_snapshot_incarnation<'a, Agent>(
    observed: Option<(&'a str, &'a Agent)>,
    expected: &str,
) -> Result<&'a Agent, ObservationSnapshotFailure> {
    let Some((created, agent)) = observed else {
        return Err(ObservationSnapshotFailure::Missing);
    };
    if created != expected {
        return Err(ObservationSnapshotFailure::Incarnation);
    }
    Ok(agent)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReleaseFailure<'a, Error> {
    InspectRetained,
    ReplyRetained(&'a Error),
    PublishCurrent,
}

// Rule — Preserve the exact retained error of an already terminal subscriber.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_release_failure_rule(terminal, observed, result),
))]
pub fn observation_release_failure<'a, Error>(
    terminal: bool,
    observed: Option<Option<&'a Error>>,
) -> ReleaseFailure<'a, Error> {
    match (terminal, observed) {
        (true, None) => ReleaseFailure::InspectRetained,
        (true, Some(Some(error))) => ReleaseFailure::ReplyRetained(error),
        _ => ReleaseFailure::PublishCurrent,
    }
}

// Rule — Only several subscribers and a partial batch justify waiting for another release request.
#[cfg_attr(verus_keep_ghost, verus_spec(wait =>
    ensures observation_release_wait_rule(subscribers, queued, limit, wait),
))]
pub fn observation_release_wait(subscribers: usize, queued: usize, limit: usize) -> bool {
    subscribers > 1 && queued < limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationFenceStep {
    Refuse,
    Submit,
    Receive,
}

// Rule — Offer a release check only while the Store is ready and await it only if the queue accepted it.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures observation_fence_step_rule(ready, submitted, step),
))]
pub fn observation_fence_step(ready: bool, submitted: Option<bool>) -> ObservationFenceStep {
    if !ready {
        return ObservationFenceStep::Refuse;
    }
    match submitted {
        None => ObservationFenceStep::Submit,
        Some(true) => ObservationFenceStep::Receive,
        Some(false) => ObservationFenceStep::Refuse,
    }
}

// Rule — Append the exact release request received before the shared deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(request =>
    ensures observation_release_receive_rule(&observed, &request),
))]
pub fn observation_release_receive<Request, Timeout>(
    observed: Result<Option<Request>, Timeout>,
) -> Option<Request> {
    match observed {
        Ok(request) => request,
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationReleaseDispatch<Error> {
    Closed,
    MembershipError(Error),
    Inspect,
}

// Rule — Drop a closed reply, preserve a completed membership failure, and otherwise inspect custody.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures observation_release_dispatch_rule(closed, &membership, &action),
))]
pub fn observation_release_dispatch<Error>(
    closed: bool,
    membership: Result<(), Error>,
) -> ObservationReleaseDispatch<Error> {
    if closed {
        return ObservationReleaseDispatch::Closed;
    }
    match membership {
        Err(error) => ObservationReleaseDispatch::MembershipError(error),
        Ok(()) => ObservationReleaseDispatch::Inspect,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationReleaseFactError<'a, Error> {
    Missing,
    Read(&'a Error),
}

// Rule — A release uses only its selected Store result and preserves its exact read failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_release_fact_rule(selected, &result),
))]
pub fn observation_release_fact<Fact, Error>(
    selected: Option<&Result<Fact, Error>>,
) -> Result<&Fact, ObservationReleaseFactError<'_, Error>> {
    match selected {
        Some(Ok(fact)) => Ok(fact),
        Some(Err(error)) => Err(ObservationReleaseFactError::Read(error)),
        None => Err(ObservationReleaseFactError::Missing),
    }
}
