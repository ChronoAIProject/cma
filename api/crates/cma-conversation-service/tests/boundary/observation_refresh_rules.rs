use cma_conversation_service::observation_refresh_rules::{
    observation_refresh, observation_refresh_collect, observation_refresh_cycle, observation_refresh_lane,
    observation_refresh_member, observation_refresh_membership, observation_refresh_publication,
    observation_refresh_snapshot, observation_retained_lane, ObservationLaneAdmission,
    ObservationRefresh, ObservationRefreshMembership, ObservationRefreshPublication,
    ObservationRefreshSnapshot, ObservationRefreshWake,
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

#[test]
fn refresh_snapshot_forwards_only_the_exact_reached_store_result() {
    use ObservationRefreshSnapshot::{Deliver, InspectError, Revoke, Skip};
    let valid = Some(Ok::<u64, u8>(41));
    let failed = Some(Err::<u64, u8>(16));
    assert!(matches!(observation_refresh_snapshot(&None::<Result<u64, u8>>, None), Skip));
    assert!(matches!(observation_refresh_snapshot(&valid, None), Deliver(Ok(41))));
    assert!(matches!(observation_refresh_snapshot(&failed, None), InspectError(16)));
    assert!(matches!(observation_refresh_snapshot(&failed, Some(true)), Revoke));
    assert!(matches!(observation_refresh_snapshot(&failed, Some(false)), Deliver(Err(16))));
}

#[test]
fn refresh_publication_preserves_terminal_notice_and_binds_the_new_result() {
    use ObservationRefreshPublication::{End, Keep, Publish};
    assert!(matches!(observation_refresh_publication(true, Some(&Ok::<u64, u8>(62))), Keep));
    assert!(matches!(observation_refresh_publication::<u64, u8>(false, None), End));
    assert!(matches!(observation_refresh_publication(false, Some(&Ok::<u64, u8>(99))), Publish(false, Ok(99))));
    assert!(matches!(observation_refresh_publication(false, Some(&Err::<u64, u8>(32))), Publish(true, Err(32))));
}

#[test]
fn refresh_cycle_keeps_timer_and_hint_effects_distinct() {
    let timer = observation_refresh_cycle(ObservationRefreshWake::Timer);
    let hint = observation_refresh_cycle(ObservationRefreshWake::Hint);
    assert!(!timer.hinted_only && timer.reset_interval);
    assert!(hint.hinted_only && !hint.reset_interval);
}

#[test]
fn refresh_membership_never_publishes_to_a_later_subscriber() {
    use ObservationRefreshMembership::{Inspect, Refuse, Skip};
    assert!(matches!(observation_refresh_membership::<u8>(None), Skip));
    assert!(matches!(observation_refresh_membership(Some(Err(22u8))), Refuse(22)));
    assert!(matches!(observation_refresh_membership(Some(Ok::<_, u8>(()))), Inspect));
}

#[test]
fn observation_refresh_member_keeps_the_exact_live_id_and_authorization() {
    let authorization = String::from("live");
    let (id, original) = observation_refresh_member(false, 82, &authorization).unwrap();
    assert_eq!(id, 82);
    assert!(std::ptr::eq(original, &authorization));
    assert!(observation_refresh_member(true, 91, &authorization).is_none());
}

#[test]
fn refresh_collect_preserves_every_selected_lane_in_order() {
    let lanes = [81u64, 7, 31, 3];
    let visited = std::cell::RefCell::new(Vec::new());
    let selected = observation_refresh_collect(lanes.iter(), |lane| {
        visited.borrow_mut().push(*lane);
        (*lane > 30).then_some(*lane)
    });
    assert_eq!(selected, [81, 31]);
    assert_eq!(visited.into_inner(), lanes);
    assert!(observation_refresh_collect(lanes.iter(), |_| None::<u64>).is_empty());
}
