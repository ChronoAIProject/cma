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

#[test]
fn observation_release_replies_with_the_original_terminal_error() {
    let first = "permission ended";
    let current = "read temporarily unavailable";
    assert!(matches!(
        observation_release_failure::<&str>(true, None),
        ReleaseFailure::InspectRetained
    ));
    let ReleaseFailure::ReplyRetained(reply) = observation_release_failure(true, Some(Some(&first)))
    else {
        panic!("the original terminal notice must be used");
    };
    assert!(std::ptr::eq(reply, &first));
    assert!(matches!(
        observation_release_failure::<&str>(true, Some(None)),
        ReleaseFailure::PublishCurrent
    ));
    assert!(matches!(
        observation_release_failure(false, Some(Some(&current))),
        ReleaseFailure::PublishCurrent
    ));
}

#[test]
fn observation_release_waits_only_for_a_partial_batch_with_multiple_readers() {
    assert!(!observation_release_wait(0, 1, 100));
    assert!(!observation_release_wait(1, 1, 100));
    assert!(observation_release_wait(2, 99, 100));
    assert!(!observation_release_wait(2, 100, 100));
}
