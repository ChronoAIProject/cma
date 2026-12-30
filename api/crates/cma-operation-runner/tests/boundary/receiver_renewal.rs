use cma_operation_runner::receiver_renewal::renewal_window_is_live;

#[test]
fn renewal_refuses_expiry_and_inadequate_grant() {
    assert!(renewal_window_is_live(1, 1, 999_999, 1_000_000));
    assert!(!renewal_window_is_live(0, 1, 999_999, 1_000_000));
    assert!(!renewal_window_is_live(1, 0, 999_999, 1_000_000));
    assert!(!renewal_window_is_live(1, 1, 1_000_000, 1_000_000));
    assert!(!renewal_window_is_live(1, 1, 1_000_001, 1_000_000));
    assert!(renewal_window_is_live(
        u128::MAX,
        u128::MAX,
        u128::MAX - 1,
        u128::MAX
    ));
}
