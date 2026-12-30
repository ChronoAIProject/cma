use cma_usage::usage_export::{
    inventory_records::{inventory_advance, inventory_limit, read_inventory},
    EvidenceError,
};
use mongodb::bson::doc;

#[test]
fn allocated_inventory_checks_custody_before_resuming() {
    let row = doc! {
        "_id":"namespace",
        "document_schema_version":1_i64,
        "owner_issuer":"issuer",
        "registered":7_i64,
        "owner_kind_unresolved":7_i64,
        "complete":false,
        "after":"sandbox-seven",
    };
    assert_eq!(
        read_inventory(&row, "issuer"),
        Ok(Some(("sandbox-seven", 7)))
    );
    let mut complete = row.clone();
    complete.insert("complete", true);
    complete.remove("after");
    assert_eq!(read_inventory(&complete, "issuer"), Ok(None));
    complete.insert("owner_kind_unresolved", 6_i64);
    assert_eq!(
        read_inventory(&complete, "issuer"),
        Err(EvidenceError::Corrupt)
    );
    assert_eq!(read_inventory(&row, "other"), Err(EvidenceError::Corrupt));
    for key in [
        "document_schema_version",
        "owner_issuer",
        "registered",
        "owner_kind_unresolved",
        "complete",
        "after",
    ] {
        let mut invalid = row.clone();
        invalid.remove(key);
        assert_eq!(
            read_inventory(&invalid, "issuer"),
            Err(EvidenceError::Corrupt)
        );
    }
    assert!(inventory_limit(1));
    assert!(inventory_limit(32));
    assert!(!inventory_limit(0));
    assert!(!inventory_limit(33));
}

#[test]
fn allocated_inventory_counts_only_retained_streams() {
    assert_eq!(inventory_advance(0, true), Ok(1));
    assert_eq!(inventory_advance(i64::MAX - 1, true), Ok(i64::MAX));
    assert_eq!(
        inventory_advance(i64::MAX, true),
        Err(EvidenceError::Corrupt)
    );
    assert_eq!(inventory_advance(7, false), Err(EvidenceError::Corrupt));
}

#[test]
fn measured_minute_selection_preserves_cutoff_and_replay() {
    use cma_usage::usage_export::measured_selection::{
        measured_window, select_measured_minute, MeasuredMinuteSelection,
    };

    assert_eq!(measured_window(119), (0, 0));
    assert_eq!(measured_window(179), (0, 0));
    assert_eq!(measured_window(180), (60, 0));
    assert_eq!(measured_window(2_592_061), (2_591_940, 60));
    assert_eq!(
        select_measured_minute(180, 60, true, 60, 240, 120),
        Some(MeasuredMinuteSelection {
            minute: 120,
            replay: true
        })
    );
    assert_eq!(
        select_measured_minute(180, 60, false, 60, 240, 120),
        Some(MeasuredMinuteSelection {
            minute: 180,
            replay: false
        })
    );
    assert_eq!(
        select_measured_minute(240, 180, false, 60, 240, 120),
        Some(MeasuredMinuteSelection {
            minute: 180,
            replay: true
        })
    );
    assert_eq!(select_measured_minute(300, 240, false, 60, 240, 120), None);
    assert_eq!(select_measured_minute(240, 180, true, 60, 240, 240), None);
}
