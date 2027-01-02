use super::owner_gate::settlement_is_closed;

#[test]
fn missing_and_unresolved_debts_each_hold() {
    assert!(settlement_is_closed(true, true));
    assert!(!settlement_is_closed(false, true));
    assert!(!settlement_is_closed(true, false));
    assert!(!settlement_is_closed(false, false));
}
