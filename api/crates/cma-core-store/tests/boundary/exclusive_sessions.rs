use cma_core_store::sandbox_storage::exclusive_sessions::rules::{
    exclusive_admission, exclusive_epoch_bson, exclusive_observed_epoch, exclusive_parent_fence,
    exclusive_renewal, exclusive_retained_reclaim, exclusive_stamp_millis, ExclusiveAdmission,
    ExclusiveReclaim, ParentFence,
};

#[test]
fn exclusive_authority_uses_the_legacy_signed_epoch() {
    assert_eq!(exclusive_epoch_bson(19), 19);
    assert_eq!(exclusive_epoch_bson(9_223_372_036_854_775_807), i64::MAX);
    assert_eq!(exclusive_epoch_bson(9_223_372_036_854_775_808), i64::MIN);
    assert_eq!(exclusive_epoch_bson(u64::MAX), -1);
}

#[test]
fn desktop_time_projection_keeps_the_original_epoch_floor() {
    assert_eq!(exclusive_stamp_millis(i64::MIN), 0);
    assert_eq!(exclusive_stamp_millis(0), 0);
    assert_eq!(exclusive_stamp_millis(15_009), 15_009);
    assert_eq!(exclusive_stamp_millis(i64::MAX), 9_223_372_036_854_775_807);
}

#[test]
fn exclusive_parent_fence_preserves_the_previous_epoch() {
    assert_eq!(exclusive_parent_fence(None), ParentFence::Advance);
    assert_eq!(exclusive_parent_fence(Some(27)), ParentFence::Keep(27));
    assert_eq!(
        exclusive_parent_fence(Some(u64::MAX)),
        ParentFence::Keep(-1)
    );
}

#[test]
fn exclusive_observed_epoch_requires_a_nonnegative_signed_value() {
    assert_eq!(exclusive_observed_epoch(None), None);
    assert_eq!(exclusive_observed_epoch(Some(-1)), None);
    assert_eq!(exclusive_observed_epoch(Some(0)), Some(0));
    assert_eq!(
        exclusive_observed_epoch(Some(i64::MAX)),
        Some(9_223_372_036_854_775_807)
    );
}

#[test]
fn exclusive_upsert_must_confirm_the_original_session() {
    use ExclusiveAdmission::{Inserted, InspectRetained, Unavailable};

    assert_eq!(
        exclusive_admission("desktop-a", Some(Some("desktop-a")), 0, 0),
        Inserted
    );
    assert_eq!(
        exclusive_admission("desktop-a", Some(Some("desktop-b")), 1, 0),
        Unavailable
    );
    assert_eq!(
        exclusive_admission("desktop-a", Some(None), 1, 0),
        Unavailable
    );
    assert_eq!(
        exclusive_admission("desktop-a", None, 1, 0),
        InspectRetained
    );
    assert_eq!(exclusive_admission("desktop-a", None, 1, 1), Unavailable);
    assert_eq!(exclusive_admission("desktop-a", None, 0, 0), Unavailable);
}

#[test]
fn exclusive_renewal_needs_exactly_one_lease() {
    assert!(exclusive_renewal(1));
    assert!(!exclusive_renewal(0));
    assert!(!exclusive_renewal(2));
}

#[test]
fn exclusive_reclaim_requires_valid_nonfuture_retained_text() {
    use ExclusiveReclaim::{Expired, Live, Unknown};

    let now = b"2026-11-06T00:01:30Z";
    assert_eq!(exclusive_retained_reclaim("not a date", now), Unknown);
    assert_eq!(
        exclusive_retained_reclaim("2026-11-06T00:01:31Z", now),
        Live
    );
    assert_eq!(
        exclusive_retained_reclaim("2026-11-06T00:01:30Z", now),
        Expired
    );
    assert_eq!(
        exclusive_retained_reclaim("2026-11-06T00:01:29Z", now),
        Expired
    );
}
