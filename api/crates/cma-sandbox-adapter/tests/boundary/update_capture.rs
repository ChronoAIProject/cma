use cma_sandbox_adapter::hosted_capture_offer;

#[test]
fn one_frame_retains_first_update() {
    let mut slot = None;
    assert_eq!(hosted_capture_offer(&mut slot, "first"), Ok(()));
    assert_eq!(hosted_capture_offer(&mut slot, "second"), Err("second"));
    assert_eq!(slot, Some("first"));
}
