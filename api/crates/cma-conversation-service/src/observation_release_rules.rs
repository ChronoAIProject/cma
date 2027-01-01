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
