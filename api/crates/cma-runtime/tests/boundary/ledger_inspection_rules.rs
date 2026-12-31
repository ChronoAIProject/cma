use cma_runtime::ledger_inspection_rules::{
    closed_copy_complete, closed_database_fits, closed_inspection_limits,
    closed_inspection_metadata, copy_releases_reserve, database_stamp_matches, DatabaseStamp,
    InspectionMetadataHold, InspectionMode,
};

#[test]
fn database_stamp_requires_both_original_times_and_length() {
    let current = DatabaseStamp {
        length: 8,
        modified: (2, 3),
        changed: (4, 5),
    };
    assert!(database_stamp_matches(&current, &current));
    assert!(!database_stamp_matches(
        &DatabaseStamp {
            changed: (4, 6),
            ..current
        },
        &current
    ));
    assert!(!database_stamp_matches(
        &DatabaseStamp {
            modified: (2, 4),
            ..current
        },
        &current
    ));
    assert!(!database_stamp_matches(
        &DatabaseStamp {
            length: 9,
            ..current
        },
        &current
    ));
}

#[test]
fn closed_copy_accepts_only_the_stamped_length() {
    let stamp = DatabaseStamp {
        length: 8,
        modified: (2, 3),
        changed: (4, 5),
    };
    assert!(closed_copy_complete(8, &stamp));
    assert!(!closed_copy_complete(7, &stamp));
    assert!(!closed_copy_complete(9, &stamp));
}

#[test]
fn stage_mirrors_only_an_exhausted_reserve() {
    assert!(copy_releases_reserve(0));
    assert!(!copy_releases_reserve(1));
    assert!(!copy_releases_reserve(u64::MAX));
}

#[test]
fn closed_and_retained_inspection_keep_their_distinct_limits() {
    assert_eq!(
        closed_inspection_limits(InspectionMode::Fresh),
        (524_288, true)
    );
    assert_eq!(
        closed_inspection_limits(InspectionMode::Retained(2)),
        (8192, false)
    );
    assert_eq!(
        closed_inspection_limits(InspectionMode::Retained(u32::MAX)),
        (17_592_186_040_320, false)
    );
}

#[test]
fn metadata_refuses_at_the_first_original_predicate() {
    use InspectionMetadataHold::{Directory, File, LinkCount, Mode, Owner};
    assert!(matches!(
        closed_inspection_metadata(0, false, false, 2, 0o777, 1, 2),
        Some(Directory)
    ));
    assert!(matches!(
        closed_inspection_metadata(1, true, false, 2, 0o777, 1, 2),
        Some(File)
    ));
    assert!(matches!(
        closed_inspection_metadata(1, false, true, 2, 0o777, 1, 2),
        Some(LinkCount)
    ));
    assert!(matches!(
        closed_inspection_metadata(1, false, true, 1, 0o640, 1, 2),
        Some(Mode)
    ));
    assert!(matches!(
        closed_inspection_metadata(1, false, true, 1, 0o600, 1, 2),
        Some(Owner)
    ));
    assert!(closed_inspection_metadata(0, true, false, 2, 0o700, 2, 2).is_none());
}

#[test]
fn held_database_matches_its_original_slot_and_bound() {
    let stamp = DatabaseStamp {
        length: 8,
        modified: (2, 3),
        changed: (4, 5),
    };
    let original = [(2, 3), (4, 5), (6, 7)];
    assert!(closed_database_fits(original, (4, 5), &stamp, 8));
    assert!(!closed_database_fits(original, (6, 7), &stamp, 8));
    assert!(!closed_database_fits(original, (4, 5), &stamp, 7));
}
