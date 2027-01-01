use std::collections::BTreeSet;

use cma_ops::{archive_readback::validate_bson, archive_readback_rules::*};
use mongodb::bson::{doc, serialize_to_vec};

#[test]
fn archive_binding_checks_exact_wire_evidence() {
    assert!(archive_manifest_header(1, "original", "original"));
    assert!(!archive_manifest_header(2, "original", "original"));
    assert!(!archive_manifest_header(1, "other", "original"));
    assert!(archive_digest_agrees("digest", "digest"));
    assert!(!archive_digest_agrees("different", "digest"));
    assert!(archive_original_bytes(b"literal", b"literal"));
    assert!(!archive_original_bytes(b"literaL", b"literal"));
    assert!(!archive_original_bytes(b"literal\0", b"literal"));
    assert!(archive_original_bytes(&[], &[]));
}

#[test]
fn archive_file_reconstruction_requires_the_actual_digest_and_length() {
    assert!(matches!(
        archive_file_contents(false, 0, 19),
        Some(ArchiveFileContents::NonFile)
    ));
    assert!(archive_file_contents(false, 1, 19).is_none());
    let expected = archive_file_contents(true, 2, 8).unwrap();
    assert!(matches!(
        expected,
        ArchiveFileContents::Regular { length: 8 }
    ));
    assert!(archive_file_rebuilt(&expected, 8, "exact", "exact"));
    assert!(!archive_file_rebuilt(&expected, 7, "exact", "exact"));
    assert!(!archive_file_rebuilt(&expected, 8, "other", "exact"));
    assert!(!archive_file_rebuilt(
        &ArchiveFileContents::NonFile,
        0,
        "other",
        "exact"
    ));
    assert!(archive_reconstruction_size(8, 8));
    assert!(!archive_reconstruction_size(7, 8));
}

#[test]
fn archive_database_requires_both_complete_totals() {
    assert!(archive_database_extent(2, 2, 100, 100));
    assert!(!archive_database_extent(1, 2, 100, 100));
    assert!(!archive_database_extent(2, 2, 99, 100));
    assert!(!archive_database_extent(1, 2, 101, 100));
}

#[test]
fn archive_roles_are_exact_and_nonempty() {
    assert!(!archive_role_has_records(0));
    assert!(archive_role_has_records(1));
    assert!(!archive_role_retained(&[], "home"));
    assert!(archive_role_retained(&["other", "home"], "home"));
    assert!(!archive_role_retained(&["other", "home"], "Home"));
}

#[test]
fn archive_bson_requires_exact_frames_and_distinct_ids() {
    assert_eq!(archive_bson_extent(9, 5, None), Some(9));
    assert_eq!(archive_bson_extent(10, 5, Some(5)), Some(10));
    for (bytes, offset, width) in [
        (9, 5, Some(5)),
        (10, 5, Some(4)),
        (9, 6, None),
        (9, 0, Some(-1)),
        (9, 10, None),
    ] {
        assert_eq!(archive_bson_extent(bytes, offset, width), None);
    }
    assert_eq!(archive_bson_record(true, 12), Some(13));
    assert_eq!(archive_bson_record(false, 12), None);
    assert_eq!(archive_bson_record(true, u64::MAX), None);

    let first = serialize_to_vec(&doc! {"_id":"original","value":1}).unwrap();
    let other = serialize_to_vec(&doc! {"_id":"other","value":1}).unwrap();
    let duplicate = serialize_to_vec(&doc! {"_id":"original","value":2}).unwrap();
    let mut ids = BTreeSet::new();
    assert_eq!(validate_bson(&first, &mut ids), Ok(1));
    assert_eq!(validate_bson(&other, &mut ids), Ok(1));
    assert!(validate_bson(&duplicate, &mut ids).is_err());
    assert!(validate_bson(&first[..first.len() - 1], &mut BTreeSet::new()).is_err());
    assert!(validate_bson(
        &serialize_to_vec(&doc! {"value":1}).unwrap(),
        &mut BTreeSet::new()
    )
    .is_err());
}

#[test]
fn archive_policy_requires_every_retained_field() {
    let retained = || ArchivePolicy {
        format: 1,
        bucket: "fixture",
        metageneration: "2",
        permanent_hold: true,
        private_uniform_access: true,
        independent_read_only: true,
    };
    assert!(archive_policy_agrees(retained(), retained()));
    for changed in [
        ArchivePolicy {
            format: 2,
            ..retained()
        },
        ArchivePolicy {
            bucket: "other",
            ..retained()
        },
        ArchivePolicy {
            metageneration: "3",
            ..retained()
        },
        ArchivePolicy {
            permanent_hold: false,
            ..retained()
        },
        ArchivePolicy {
            private_uniform_access: false,
            ..retained()
        },
        ArchivePolicy {
            independent_read_only: false,
            ..retained()
        },
    ] {
        assert!(!archive_policy_agrees(retained(), changed));
    }
}

#[test]
fn archive_private_outputs_use_the_original_mode() {
    assert_eq!(archive_private_output(), 0o600);
}
