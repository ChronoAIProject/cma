use cma_sandbox_adapter::hosted_capture_offer;

#[test]
fn one_frame_retains_first_update() {
    let mut slot = None;
    assert_eq!(hosted_capture_offer(&mut slot, "first"), Ok(()));
    assert_eq!(hosted_capture_offer(&mut slot, "second"), Err("second"));
    assert_eq!(slot, Some("first"));
}

#[test]
fn capture_overflow_and_relay_mode_preserve_original_boundaries() {
    use cma_sandbox_adapter::update_capture_policy::*;
    assert!(hosted_capture_read_allowed(false));
    assert!(!hosted_capture_read_allowed(true));
    for (mode, bounded, observed) in [
        (RelayMode::Legacy, false, true),
        (RelayMode::LegacyCapture, false, false),
        (RelayMode::Bounded, true, true),
        (RelayMode::Admitted, true, true),
        (RelayMode::Capture, false, false),
    ] {
        assert_eq!(hosted_relay_bounded(mode), bounded);
        assert_eq!(hosted_relay_entry_observed(mode), observed);
    }
}
