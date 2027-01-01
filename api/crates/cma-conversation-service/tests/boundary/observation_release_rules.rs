use cma_conversation_service::observation_release_rules::*;

#[test]
fn observation_release_selects_only_the_named_live_subscriber() {
    use SubscriberRelease::{Inspect, Ready, Refused};
    assert_eq!(observation_release_subscriber(Some(true), Some(19), None), Inspect(19));
    assert_eq!(observation_release_subscriber(Some(true), Some(19), Some(Some(false))), Ready);
    assert_eq!(observation_release_subscriber(Some(true), Some(19), Some(Some(true))), Refused);
    assert_eq!(observation_release_subscriber(Some(true), Some(19), Some(None)), Refused);
    assert_eq!(observation_release_subscriber(Some(true), None, Some(Some(false))), Refused);
    assert_eq!(observation_release_subscriber(Some(false), Some(19), Some(Some(false))), Refused);
}

#[test]
fn observation_header_uses_only_the_exact_snapshot_incarnation() {
    let present = (8u64, 13u64);
    assert_eq!(observation_snapshot_incarnation(Some(("created", &present)), "created"), Ok(&(8, 13)));
    assert_eq!(observation_snapshot_incarnation(Some(("newer", &present)), "created"),
        Err(ObservationSnapshotFailure::Incarnation));
    assert_eq!(observation_snapshot_incarnation::<(u64, u64)>(None, "created"),
        Err(ObservationSnapshotFailure::Missing));
}
