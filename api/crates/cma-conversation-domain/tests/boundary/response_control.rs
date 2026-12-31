use cma_conversation_domain::response_control::{
    control_target_is_active, shows_send_now, supports_control, valid_review_page,
    waits_for_review, ControlKind, SendNowState, MAX_REVIEW_ROWS,
};

#[test]
fn each_control_needs_its_own_support() {
    for bits in 0..8u8 {
        let [interrupt, steer, approval] = [1, 2, 4].map(|bit| bits & bit != 0);
        let supports = |kind| supports_control(kind, interrupt, steer, approval);
        assert_eq!(supports(ControlKind::Interrupt), interrupt);
        assert_eq!(supports(ControlKind::Steer), steer);
        assert_eq!(supports(ControlKind::Approval), approval);
        assert!(!supports(ControlKind::Message));
    }
}

#[test]
fn a_control_needs_the_active_turn() {
    assert!(control_target_is_active(false, Some(4), Some(4)));
    assert!(!control_target_is_active(true, Some(4), Some(4)));
    assert!(!control_target_is_active(false, Some(4), Some(5)));
    assert!(!control_target_is_active(false, Some(4), None));
    assert!(!control_target_is_active(false, None, Some(4)));
    assert!(!control_target_is_active(false, None, None));
}

#[test]
fn send_now_needs_every_condition() {
    for bits in 0..64u8 {
        let [cancel, own_session, interruptible, stored, unfunded, permitted] =
            [1, 2, 4, 8, 16, 32].map(|bit| bits & bit != 0);
        let state = SendNowState {
            cancel,
            own_session,
            interruptible,
            stored,
            unfunded,
            permitted,
        };
        assert_eq!(shows_send_now(true, state), bits == 63);
        assert!(!shows_send_now(false, state));
    }
}

#[test]
fn a_review_page_has_four_rows_at_most() {
    assert!(valid_review_page(1, 0));
    assert!(valid_review_page(MAX_REVIEW_ROWS, i64::MAX as u64));
    assert!(!valid_review_page(0, 0));
    assert!(!valid_review_page(MAX_REVIEW_ROWS + 1, 0));
    assert!(!valid_review_page(1, i64::MAX as u64 + 1));
}

#[test]
fn only_an_open_dispatch_waits_for_review() {
    assert!(waits_for_review(true, false, true));
    assert!(!waits_for_review(false, false, true));
    assert!(!waits_for_review(true, true, true));
    assert!(!waits_for_review(true, false, false));
}
