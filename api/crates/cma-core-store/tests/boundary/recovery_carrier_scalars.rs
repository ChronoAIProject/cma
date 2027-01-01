use cma_core_store::{
    agent_capacity_recovery::carrier_scalars::{
        recovery_carrier_long_fits, recovery_carrier_text_fits,
    },
    rules::lower_hex_64,
};
use mongodb::bson::doc;

#[test]
fn carrier_text_bounds_count_unicode_scalars() {
    let short = "雪é";
    assert!(recovery_carrier_text_fits(short.chars().count(), 1, 2));
    assert!(!recovery_carrier_text_fits(0, 1, 2));
    assert!(!recovery_carrier_text_fits("雪é猫".chars().count(), 1, 2));
    assert!(lower_hex_64("a1".repeat(32).as_bytes()));
    assert!(!lower_hex_64("A1".repeat(32).as_bytes()));
    assert!(!lower_hex_64("é".repeat(32).as_bytes()));
}

#[test]
fn carrier_long_bounds_keep_signed_bson_values() {
    let signed = doc! {"low": 1_i64, "high": i64::MAX, "zero": 0_i64};
    assert!(recovery_carrier_long_fits(
        signed.get_i64("low").ok(),
        1,
        i64::MAX
    ));
    assert!(recovery_carrier_long_fits(
        signed.get_i64("high").ok(),
        1,
        i64::MAX
    ));
    assert!(!recovery_carrier_long_fits(
        signed.get_i64("zero").ok(),
        1,
        i64::MAX
    ));
    assert!(!recovery_carrier_long_fits(
        signed.get_i64("high").ok(),
        1,
        i64::MAX - 1
    ));
    let wrong_type = doc! {"low": 1_i32};
    assert!(!recovery_carrier_long_fits(
        wrong_type.get_i64("low").ok(),
        1,
        i64::MAX
    ));
}
