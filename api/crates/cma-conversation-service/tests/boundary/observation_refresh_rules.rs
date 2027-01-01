use cma_conversation_service::observation_refresh_rules::{
    observation_refresh, observation_refresh_lane, observation_retained_lane, ObservationLaneAdmission,
    ObservationRefresh,
};
use std::cmp::Ordering;

#[test]
fn refresh_uses_the_exact_token_and_strict_window() {
    let original = ("agent", "created", "host", 7);
    for stale in [
        ("other", "created", "host", 7),
        ("agent", "different", "host", 7),
        ("agent", "created", "other", 7),
        ("agent", "created", "host", 8),
    ] {
        assert_eq!(
            observation_refresh(original, stale, Ordering::Less, Some(true)),
            ObservationRefresh::Revoke,
        );
    }
    for expired in [Ordering::Equal, Ordering::Greater] {
        assert_eq!(
            observation_refresh(original, original, expired, None),
            ObservationRefresh::Revoke,
        );
    }
    assert_eq!(observation_refresh(original, original, Ordering::Less, None), ObservationRefresh::Renew);
    assert_eq!(observation_refresh(original, original, Ordering::Less, Some(false)), ObservationRefresh::Revoke);
    assert_eq!(observation_refresh(original, original, Ordering::Less, Some(true)), ObservationRefresh::InspectSnapshot);
}

#[test]
fn retained_observation_lane_keeps_the_exact_identity_and_live_result() {
    use ObservationLaneAdmission::{Current, InspectCurrent, Refused};
    let original = ("agent-a", "start-1", "owner-a", 9);
    assert_eq!(observation_retained_lane(original, original, None), InspectCurrent);
    assert_eq!(observation_retained_lane(original, original, Some(true)), Current);
    assert_eq!(observation_retained_lane(original, original, Some(false)), Refused);
    for changed in [
        ("agent-b", "start-1", "owner-a", 9),
        ("agent-a", "start-2", "owner-a", 9),
        ("agent-a", "start-1", "owner-b", 9),
        ("agent-a", "start-1", "owner-a", 10),
    ] {
        assert_eq!(observation_retained_lane(original, changed, None), Refused);
        assert_eq!(observation_retained_lane(original, changed, Some(true)), Refused);
    }
}

#[test]
fn observation_refresh_uses_the_whole_lane_and_reads_the_reached_hint() {
    use std::collections::BTreeMap;
    let subscribers = BTreeMap::from([(2, false), (7, true), (9, false)]);
    let seen = std::cell::Cell::new(0);
    assert!(observation_refresh_lane(
        subscribers.values(),
        |live| {
            seen.set(seen.get() + 1);
            assert!(seen.get() <= 2);
            *live
        },
        false,
        || panic!("regular refresh must not read the hint set"),
    ));
    assert_eq!(seen.get(), 2);
    assert!(observation_refresh_lane(subscribers.values(), |live| *live, true, || true));
    assert!(!observation_refresh_lane(subscribers.values(), |live| *live, true, || false));
    let ended = BTreeMap::from([(2, false), (7, false)]);
    assert!(!observation_refresh_lane(
        ended.values(),
        |live| *live,
        true,
        || panic!("a terminal lane must not read the hint set"),
    ));
}
