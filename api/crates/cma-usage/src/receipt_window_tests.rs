use super::*;

#[test]
fn measured_receipt_discovery_checks_owner_and_window() {
    let id = "sandbox".to_owned();
    let payer = "owner".to_owned();
    let window = IndexedWindow {
        schema: Some(2), revision: 1, sandbox: &id, owner: &payer, start: 100, end: 200,
    };
    let query = ReceiptPoint { schema: 2, sandbox: &id, owner: &payer, at: 100 };
    assert!(matches!(window_decision(&window, &query, false), WindowDecision::Select));
    assert!(matches!(window_decision(&window, &query, true), WindowDecision::Corrupt));
    let non_owner = ReceiptPoint { owner: "another", ..query };
    assert!(matches!(window_decision(&window, &non_owner, true), WindowDecision::OtherOwner));
    let bad_schema = IndexedWindow { schema: None, ..window };
    assert!(matches!(window_decision(&bad_schema, &non_owner, false), WindowDecision::Corrupt));
    let excluded = ReceiptPoint { at: 200, ..non_owner };
    assert!(matches!(window_decision(&window, &excluded, false), WindowDecision::Corrupt));
}
