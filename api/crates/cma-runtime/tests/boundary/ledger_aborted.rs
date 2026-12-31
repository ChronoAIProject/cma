use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::ledger_aborted::{
    abandoned_stamp, conversion_stage_entry, reserve_prefix_fits, unpublished_barrier,
    unpublished_database, unpublished_file, unpublished_inventory_matches,
    unpublished_removal_order, unpublished_stage, Stamp, UnpublishedBarrier, UnpublishedDatabase,
};

#[test]
fn owned_artifact_stamp_preserves_exact_identity() {
    let directory = abandoned_stamp(true, false, 3, 4, 4, 5, 6, 0o700, 100).unwrap();
    assert_eq!(
        (
            directory.device,
            directory.inode,
            directory.mode,
            directory.size,
            directory.directory
        ),
        (5, 6, 0o700, 0, true)
    );
    let file = abandoned_stamp(false, true, 1, 4, 4, 5, 6, 0o600, 100).unwrap();
    assert_eq!((file.size, file.directory), (100, false));
    assert!(abandoned_stamp(false, true, 2, 4, 4, 5, 6, 0o600, 100).is_none());
    assert!(abandoned_stamp(true, false, 3, 5, 4, 5, 6, 0o700, 100).is_none());
}

#[test]
fn unpublished_file_respects_its_supplied_bound() {
    assert!(unpublished_file(true, 1, 4, 4, 0o600, 0, 0));
    assert!(unpublished_file(true, 1, 4, 4, 0o600, 16, 16));
    assert!(!unpublished_file(true, 1, 4, 4, 0o600, 1, 0));
    assert!(!unpublished_file(true, 1, 4, 4, 0o640, 0, 0));
}

#[test]
fn incomplete_stage_must_be_a_private_directory() {
    assert!(unpublished_stage(true, 0o700));
    assert!(!unpublished_stage(false, 0o700));
    assert!(!unpublished_stage(true, 0o750));
}

#[test]
fn reserve_prefix_requires_every_fill_byte_and_the_original_limit() {
    assert_eq!(reserve_prefix_fits(14, 16, &[0xa5, 0xa5]), Some(16));
    assert!(reserve_prefix_fits(15, 16, &[0xa5, 0xa5]).is_none());
    assert!(reserve_prefix_fits(14, 16, &[0xa5, 0x00]).is_none());
}

#[test]
fn only_the_conversion_root_may_be_a_directory() {
    let state = [PathPart::Root, PathPart::Normal(b"stage")];
    let child = [
        PathPart::Root,
        PathPart::Normal(b"stage"),
        PathPart::Normal(b"file"),
    ];
    let directory = Stamp {
        device: 1,
        inode: 2,
        mode: 0o700,
        size: 0,
        directory: true,
    };
    let file = Stamp {
        device: 1,
        inode: 3,
        mode: 0o600,
        size: 1,
        directory: false,
    };
    assert!(conversion_stage_entry(&directory, &state, &state));
    assert!(conversion_stage_entry(&file, &child, &state));
    assert!(!conversion_stage_entry(&file, &state, &state));
    assert!(!conversion_stage_entry(&directory, &child, &state));
}

#[test]
fn only_the_original_inventory_authorizes_removal() {
    let original = Stamp {
        device: 1,
        inode: 2,
        mode: 0o600,
        size: 5,
        directory: false,
    };
    let different_inode = Stamp {
        inode: 3,
        ..original
    };
    let different_size = Stamp {
        size: 6,
        ..original
    };
    let expected = [(vec![PathPart::Normal(b"store")], &original)];
    assert!(unpublished_inventory_matches(&expected, &expected));
    assert!(!unpublished_inventory_matches(&[], &expected));
    assert!(!unpublished_inventory_matches(
        &[(vec![PathPart::Normal(b"store")], &different_inode)],
        &expected
    ));
    assert!(!unpublished_inventory_matches(
        &[(vec![PathPart::Normal(b"store")], &different_size)],
        &expected
    ));
    assert!(!unpublished_inventory_matches(
        &[(vec![PathPart::Normal(b"other")], &original)],
        &expected
    ));
}

#[test]
fn nonempty_database_requires_closed_inspection() {
    let active = Stamp {
        device: 1,
        inode: 2,
        mode: 0o600,
        size: 5,
        directory: false,
    };
    let empty = Stamp { size: 0, ..active };
    assert!(matches!(
        unpublished_database(Some(&active), "stage"),
        UnpublishedDatabase::InspectClosed("stage")
    ));
    assert!(matches!(
        unpublished_database(Some(&empty), "stage"),
        UnpublishedDatabase::InspectIncomplete
    ));
    assert!(matches!(
        unpublished_database(None, "stage"),
        UnpublishedDatabase::InspectIncomplete
    ));
}

#[test]
fn an_existing_barrier_requires_the_closed_database_descriptor() {
    use UnpublishedBarrier::{Absent, Hold, Verify};
    assert!(matches!(
        unpublished_barrier(true, "barrier", Some("descriptor")),
        Verify("barrier", "descriptor")
    ));
    assert!(matches!(
        unpublished_barrier(true, "barrier", None::<&str>),
        Hold
    ));
    assert!(matches!(
        unpublished_barrier(false, "barrier", Some("descriptor")),
        Absent
    ));
}

#[test]
fn unpublished_markers_precede_database_reserve_and_writer() {
    assert_eq!(
        unpublished_removal_order(
            [
                "transfer",
                "authority",
                "mutations",
                "generation-authority",
                "generation-mutations"
            ],
            "db",
            "reserve",
            "writer"
        ),
        [
            "transfer",
            "authority",
            "mutations",
            "generation-authority",
            "generation-mutations",
            "db",
            "reserve",
            "writer"
        ],
    );
}
