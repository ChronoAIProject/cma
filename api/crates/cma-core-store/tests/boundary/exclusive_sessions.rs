use cma_core_store::sandbox_storage::exclusive_sessions::rules::{
    exclusive_epoch_bson, exclusive_stamp_millis,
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
