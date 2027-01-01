use cma_core_store::agent_capacity_recovery::carrier_envelope::{
    recovery_carrier_format_matches, recovery_carrier_identity_matches, recovery_carrier_readable,
    recovery_carrier_size_fits, CARRIER_FORMAT_VERSION,
};
use mongodb::bson::doc;

#[test]
fn carrier_size_is_bounded_by_encoded_bytes() {
    assert!(recovery_carrier_size_fits(32_768));
    assert!(!recovery_carrier_size_fits(32_769));
    assert!(!recovery_carrier_size_fits(usize::MAX));
}

#[test]
fn carrier_requires_the_exact_signed_format() {
    let exact = doc! {"format_version": CARRIER_FORMAT_VERSION};
    assert!(recovery_carrier_format_matches(
        exact.get_i64("format_version").ok()
    ));
    for malformed in [
        doc! {"format_version": 2_i32},
        doc! {"format_version": 1_i64},
        doc! {"format_version": "2"},
        doc! {},
    ] {
        assert!(!recovery_carrier_format_matches(
            malformed.get_i64("format_version").ok()
        ));
    }
}

#[test]
fn carrier_binds_the_exact_request_key_and_agent() {
    assert!(recovery_carrier_identity_matches(
        "recovery", "agent", "recovery", "agent"
    ));
    assert!(!recovery_carrier_identity_matches(
        "recovery", "foreign", "recovery", "agent"
    ));
    assert!(!recovery_carrier_identity_matches(
        "another", "agent", "recovery", "agent"
    ));
}

#[test]
fn a_carrier_needs_its_size_and_its_format() {
    let format = Some(CARRIER_FORMAT_VERSION);
    assert!(recovery_carrier_readable(32_768, format));
    assert!(!recovery_carrier_readable(32_769, format));
    assert!(!recovery_carrier_readable(32_768, Some(1)));
    assert!(!recovery_carrier_readable(32_768, None));
}
