use cma_usage::inventory_snapshot_rules::{
    inventory_agent_source, inventory_decimal_number, inventory_key_precedes, inventory_scan_row,
    inventory_turn_key_allowed, InventoryAgentSource, InventoryScanRow,
};

#[test]
fn inventory_cursor_refuses_the_wrong_namespace_or_a_nonincreasing_key() {
    assert!(inventory_key_precedes(b"turn:", b"turn:a"));
    assert!(inventory_key_precedes(b"turn:a", "turn:é".as_bytes()));
    assert!(!inventory_key_precedes(b"turn:a", b"turn:a"));
    assert!(inventory_turn_key_allowed(b"turn:", None));
    assert!(inventory_turn_key_allowed(b"turn:a", Some(b"turn:")));
    assert!(!inventory_turn_key_allowed(b"turn:a", Some(b"turn:a")));
    assert!(!inventory_turn_key_allowed(b"turn:a", Some(b"turn:b")));
    assert!(!inventory_turn_key_allowed(b"turn;", None));
    assert!(!inventory_turn_key_allowed(b"turn", None));
}

#[test]
fn inventory_agent_lookup_requires_an_unsettled_turn_and_respects_quarantine() {
    assert!(matches!(
        inventory_scan_row(true, 7),
        InventoryScanRow::Settled(8)
    ));
    assert!(matches!(
        inventory_scan_row(false, usize::MAX),
        InventoryScanRow::ReadAgent
    ));
    assert!(matches!(
        inventory_scan_row(true, usize::MAX),
        InventoryScanRow::Limit
    ));
    assert!(matches!(
        inventory_agent_source(false, true),
        InventoryAgentSource::Missing
    ));
    assert!(matches!(
        inventory_agent_source(true, true),
        InventoryAgentSource::Quarantined
    ));
    assert!(matches!(
        inventory_agent_source(true, false),
        InventoryAgentSource::Decode
    ));
}

#[test]
fn inventory_decimal_preserves_the_maximum_unsigned_value() {
    assert_eq!(inventory_decimal_number(Some(u64::MAX)), Ok(u64::MAX));
    assert_eq!(inventory_decimal_number(None), Err(()));
}
