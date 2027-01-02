use cma_usage::allocated_inventory_rules::*;

#[test]
fn retains_original_inventory_boundaries() {
    assert_eq!(inventory_page_limit(0), None);
    assert_eq!(inventory_page_limit(1), Some(1));
    assert_eq!(inventory_page_limit(32), Some(32));
    assert_eq!(inventory_page_limit(33), None);

    let mut row = InventoryFields {
        version: Some(1),
        issuer: Some("issuer"),
        registered: Some(7),
        unresolved: Some(7),
        complete: Some(true),
        after: None,
    };
    assert_eq!(
        inventory_admission(&row, "issuer"),
        InventoryAdmission::Finished
    );
    assert_eq!(
        inventory_admission(&row, "other"),
        InventoryAdmission::Corrupt
    );
    row.complete = Some(false);
    assert_eq!(
        inventory_admission(&row, "issuer"),
        InventoryAdmission::Corrupt
    );
    row.after = Some("last");
    assert_eq!(
        inventory_admission(&row, "issuer"),
        InventoryAdmission::Resume(InventoryPosition {
            after: "last",
            registered: 7
        }),
    );
    row.unresolved = Some(8);
    assert_eq!(
        inventory_admission(&row, "issuer"),
        InventoryAdmission::Corrupt
    );
    row.unresolved = Some(7);
    row.version = None;
    assert_eq!(
        inventory_admission(&row, "issuer"),
        InventoryAdmission::Corrupt
    );

    assert!(matches!(
        inventory_candidate(Some(91u64), "at"),
        InventoryCandidate::Checkpoint(91)
    ));
    assert!(matches!(
        inventory_candidate::<u64>(None, "at"),
        InventoryCandidate::Complete("at")
    ));
    assert_eq!(inventory_advance(7, "next", false), None);
    assert_eq!(inventory_advance(i64::MAX, "next", true), None);
    let next = inventory_advance(7, "next", true).unwrap();
    assert_eq!(
        next,
        InventoryPosition {
            after: "next",
            registered: 8
        }
    );

    let first_write = inventory_write(false, &next, None);
    assert_eq!(first_write.kind, InventoryWriteKind::Insert);
    assert_eq!(first_write.completed_at, None);
    assert_eq!(first_write.after, "next");
    assert_eq!((first_write.registered, first_write.unresolved), (8, 8));
    let complete = inventory_write(true, &next, Some("at"));
    assert_eq!(complete.kind, InventoryWriteKind::Replace);
    assert_eq!(complete.completed_at, Some("at"));
    assert_eq!(complete.after, "next");
    assert_eq!((complete.registered, complete.unresolved), (8, 8));
}
