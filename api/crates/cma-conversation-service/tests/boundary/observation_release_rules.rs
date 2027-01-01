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

#[test]
fn observation_fence_does_not_submit_before_readiness_or_await_a_refused_send() {
    use ObservationFenceStep::{Receive, Refuse, Submit};
    assert_eq!(observation_fence_step(false, None), Refuse);
    assert_eq!(observation_fence_step(true, None), Submit);
    assert_eq!(observation_fence_step(true, Some(false)), Refuse);
    assert_eq!(observation_fence_step(true, Some(true)), Receive);
    assert_eq!(observation_fence_step(false, Some(true)), Refuse);
}

#[test]
fn observation_release_receive_keeps_one_original_request_before_timeout() {
    assert_eq!(observation_release_receive(Ok::<_, u8>(Some(52u64))), Some(52));
    assert_eq!(observation_release_receive(Ok::<_, u8>(None::<u64>)), None);
    assert_eq!(observation_release_receive(Err::<Option<u64>, _>(9u8)), None);
}

#[test]
fn observation_release_dispatch_keeps_the_first_original_membership_error() {
    use ObservationReleaseDispatch::{Closed, Inspect, MembershipError};
    assert!(matches!(observation_release_dispatch(true, Err(11u8)), Closed));
    assert!(matches!(observation_release_dispatch(false, Err(19u8)), MembershipError(19)));
    assert!(matches!(observation_release_dispatch(false, Ok::<_, u8>(())), Inspect));
}

#[test]
fn observation_release_fact_distinguishes_missing_stored_value_and_original_error() {
    use ObservationReleaseFactError::{Missing, Read};
    assert!(matches!(observation_release_fact(Some(&Ok::<u64, u8>(73))), Ok(73)));
    assert!(matches!(observation_release_fact(Some(&Err::<u64, u8>(16))), Err(Read(16))));
    assert!(matches!(observation_release_fact::<u64, u8>(None), Err(Missing)));
}
