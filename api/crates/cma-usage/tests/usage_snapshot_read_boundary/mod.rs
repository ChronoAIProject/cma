#![cfg(feature = "reporting")]

use cma_usage::usage_snapshot_read_rules::*;

#[test]
fn continued_snapshot_keeps_the_original_expiry_and_custody_refusals() {
    assert!(matches!(
        usage_snapshot_error(true, Some(239)),
        SnapshotReadFailure::InvalidContinuation
    ));
    assert!(matches!(
        usage_snapshot_error(false, Some(239)),
        SnapshotReadFailure::DriverError
    ));
    assert!(matches!(
        usage_snapshot_error(true, Some(286)),
        SnapshotReadFailure::DriverError
    ));
    assert!(matches!(
        usage_snapshot_error(true, None),
        SnapshotReadFailure::DriverError
    ));
    assert!(!usage_recheck(0));
    assert!(usage_recheck(201));
    assert!(matches!(
        usage_custody(true, 201, 201),
        UsageCustody::Present
    ));
    assert!(matches!(
        usage_custody(true, 201, 200),
        UsageCustody::InvalidContinuation
    ));
    assert!(matches!(
        usage_custody(true, 201, 202),
        UsageCustody::InvalidContinuation
    ));
    assert!(matches!(
        usage_custody(false, 201, 200),
        UsageCustody::ChangedDuringRead
    ));
}

#[test]
fn snapshot_read_preserves_actual_id_and_owner_scope() {
    let pair = usage_row_identity(Some("fixture-sandbox"), Some("fixture-owner")).unwrap();
    assert_eq!((pair.id, pair.owner), ("fixture-sandbox", "fixture-owner"));
    assert!(usage_row_identity(Some("fixture-sandbox"), None).is_none());
    assert!(usage_row_identity(None, Some("fixture-owner")).is_none());
    assert_eq!(
        usage_owner_scope(Some("fixture-owner")),
        Some(("owner", "fixture-owner"))
    );
    assert_eq!(usage_owner_scope(None), None);
    assert_eq!(
        usage_state_lookup("fixture-sandbox"),
        ("_id", "fixture-sandbox")
    );
}

#[test]
fn page_checks_cursor_bytes_and_retains_the_last_returned_member() {
    assert!(usage_page_admitted(200, Some("é".repeat(128).as_bytes())));
    assert!(!usage_page_admitted(200, Some("é".repeat(129).as_bytes())));
    assert!(!usage_page_admitted(200, Some(b"")));
    assert!(!usage_page_admitted(201, None));
    assert!(!usage_page_admitted(0, None));
    assert_eq!(usage_cursor_revision(Some(22)), Some(22));
    assert_eq!(usage_cursor_revision(Some(0)), None);
    assert_eq!(usage_cursor_revision(Some(-1)), None);
    assert_eq!(usage_page_lookahead(200), 201);
    assert_eq!(usage_page_retained(200, 200), (200, false));
    assert_eq!(usage_page_retained(201, 200), (200, true));
}

#[test]
fn summary_requires_supported_schema_and_an_actual_nonnegative_bson_integer() {
    assert!(usage_summary_schema(Some(true)));
    assert!(!usage_summary_schema(Some(false)));
    assert!(!usage_summary_schema(None));
    assert!(matches!(
        usage_summary_quantity(StoredQuantity::Signed32(0)),
        Ok(0)
    ));
    assert!(matches!(
        usage_summary_quantity(StoredQuantity::Signed64(4_000_000_000)),
        Ok(4_000_000_000)
    ));
    assert!(matches!(
        usage_summary_quantity(StoredQuantity::Signed32(-1)),
        Err(QuantityRefusal::Negative)
    ));
    assert!(matches!(
        usage_summary_quantity(StoredQuantity::Other),
        Err(QuantityRefusal::InvalidType)
    ));
}
