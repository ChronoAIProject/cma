use cma_runtime::ledger_archive_rules::*;

#[test]
fn archive_names_select_only_two_completion_files() {
    for name in [b"ready.json".as_slice(), b"sealed.json"] {
        assert_eq!(archive_entry(name), ArchiveEntry::Completion);
    }
    for name in [b"ready.json.part".as_slice(), b"plan.json"] {
        assert_eq!(archive_entry(name), ArchiveEntry::Ordinary);
    }
    for name in [b"".as_slice(), b".", b"..", b"ready.json/extra"] {
        assert_eq!(archive_entry(name), ArchiveEntry::Invalid);
    }
}

#[test]
fn archive_creation_retries_only_an_occupied_slot_before_the_last_attempt() {
    assert_eq!(
        archive_temporary(254, -1, Some(17), 17),
        ArchiveTemporary::Retry
    );
    assert_eq!(
        archive_temporary(255, -1, Some(17), 17),
        ArchiveTemporary::Hold
    );
    assert_eq!(
        archive_temporary(0, -1, Some(13), 17),
        ArchiveTemporary::Hold
    );
    assert_eq!(
        archive_temporary(255, 8, Some(17), 17),
        ArchiveTemporary::Opened(8)
    );
}

#[test]
fn archive_barriers_sync_before_rename_and_then_sync_the_new_entry() {
    assert_eq!(
        archive_barriers(),
        [
            ArchiveBarrier::FileSync,
            ArchiveBarrier::Rename,
            ArchiveBarrier::FinalSync,
            ArchiveBarrier::DirectorySync,
        ]
    );
}

#[test]
fn archive_withdrawal_preserves_the_original_error_and_order() {
    assert_eq!(archive_withdrawal::<u64>(Ok(())), None);
    assert_eq!(
        archive_withdrawal(Err("original")),
        Some((
            "original",
            [
                ArchiveWithdrawal::Neutralize,
                ArchiveWithdrawal::FileSync,
                ArchiveWithdrawal::DirectorySync,
            ],
        ))
    );
}

#[test]
fn archive_rename_requires_a_zero_status() {
    assert!(archive_rename_succeeded(0));
    assert!(!archive_rename_succeeded(-1));
    assert!(!archive_rename_succeeded(1));
}

#[test]
fn archive_open_requires_the_exact_nonnegative_descriptor() {
    assert_eq!(archive_opened_descriptor(0), Some(0));
    assert_eq!(archive_opened_descriptor(7), Some(7));
    assert_eq!(archive_opened_descriptor(-1), None);
}

#[test]
fn stored_archive_receipt_keeps_exact_counts_and_completion() {
    let expected = ArchiveReceiptBinding {
        source: b"source",
        observation: b"observation",
        records: 3,
    };
    let stored = StoredArchiveReceipt {
        source: b"source",
        observation: b"observation",
        records: 3,
        bytes: 8,
        complete: true,
    };
    assert_eq!(stored_archive_receipt(expected, stored), Some((3, 8, true)));
    assert_eq!(
        stored_archive_receipt(
            expected,
            StoredArchiveReceipt {
                complete: false,
                ..stored
            }
        ),
        Some((3, 8, false)),
    );
    for changed in [
        StoredArchiveReceipt {
            source: b"foreign",
            ..stored
        },
        StoredArchiveReceipt {
            observation: b"foreign",
            ..stored
        },
        StoredArchiveReceipt {
            records: 2,
            ..stored
        },
        StoredArchiveReceipt {
            records: -1,
            ..stored
        },
        StoredArchiveReceipt { bytes: 0, ..stored },
        StoredArchiveReceipt {
            bytes: -1,
            ..stored
        },
    ] {
        assert_eq!(stored_archive_receipt(expected, changed), None);
    }
}

#[test]
fn archive_record_order_is_strict_in_scope_kind_and_name() {
    let current = ArchiveRecordOrder {
        scope: 3,
        kind: 2,
        name: b"abc",
    };
    assert!(archive_record_ordered(None, current));
    assert!(!archive_record_ordered(Some(current), current));
    for previous in [
        ArchiveRecordOrder {
            scope: 2,
            kind: 8,
            name: b"zzz",
        },
        ArchiveRecordOrder {
            kind: 1,
            name: b"zzz",
            ..current
        },
        ArchiveRecordOrder {
            name: b"ab",
            ..current
        },
        ArchiveRecordOrder {
            name: b"abb",
            ..current
        },
    ] {
        assert!(archive_record_ordered(Some(previous), current));
    }
    for previous in [
        ArchiveRecordOrder {
            scope: 4,
            kind: 1,
            name: b"aaa",
        },
        ArchiveRecordOrder {
            kind: 3,
            name: b"aaa",
            ..current
        },
        ArchiveRecordOrder {
            name: b"abcd",
            ..current
        },
        ArchiveRecordOrder {
            name: b"abd",
            ..current
        },
    ] {
        assert!(!archive_record_ordered(Some(previous), current));
    }
}

#[test]
fn archive_payload_bytes_refuses_the_first_overflow() {
    assert_eq!(archive_payload_bytes(u64::MAX - 1, 1), Some(u64::MAX));
    assert_eq!(archive_payload_bytes(u64::MAX, 1), None);
}

#[test]
fn archive_sqlite_receipt_preserves_the_last_signed_byte_count() {
    assert_eq!(archive_signed_bytes(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(archive_signed_bytes(i64::MAX as u64 + 1), None);
}

#[test]
fn archive_schema_layers_select_exact_extensions() {
    use cma_runtime::retirement_rules::Version::{Bounded, Collection, Indexed, Legacy};

    for (version, layers) in [
        (Legacy, (false, false, false)),
        (Indexed, (true, false, false)),
        (Collection, (true, true, false)),
        (Bounded, (false, false, true)),
    ] {
        let result = archive_schema_layers(version);
        assert_eq!((result.indexed, result.collection, result.bounded), layers);
    }
}

#[test]
fn archive_schema_pragma_requires_the_exact_value() {
    assert!(archive_schema_pragma(2, 2));
    assert!(!archive_schema_pragma(1, 2));
    assert!(!archive_schema_pragma(3, 2));
    assert!(!archive_schema_pragma(-1, 2));
}

#[test]
fn archive_schema_fields_require_all_fields_in_order() {
    let name = b"archive_metadata".as_slice();
    let sql = b"CREATE TABLE archive_metadata".as_slice();
    assert!(archive_schema_fields(&[name, sql], &[name, sql]));
    for wrong in [
        vec![name],
        vec![name, sql, name],
        vec![sql, name],
        vec![name, b"CREATE TABLE archive_metadatA".as_slice()],
    ] {
        assert!(!archive_schema_fields(&wrong, &[name, sql]));
    }
}

#[test]
fn archive_next_row_refuses_an_extra_row() {
    assert_eq!(archive_next_row(3, 4), Some(4));
    assert_eq!(archive_next_row(4, 4), None);
    assert_eq!(archive_next_row(5, 4), None);
    assert_eq!(archive_next_row(0, 0), None);
    assert_eq!(archive_next_row(u64::MAX - 1, u64::MAX), Some(u64::MAX));
}

#[test]
fn archive_row_owner_refuses_missing_or_foreign_owner() {
    assert!(archive_row_owner(Some(b"group-a"), b"group-a"));
    assert!(!archive_row_owner(Some(b"group-b"), b"group-a"));
    assert!(!archive_row_owner(None, b"group-a"));
}

#[test]
fn archive_group_totals_require_both_exact_counts() {
    assert!(archive_group_totals((3, 8), (3, 8)));
    assert!(!archive_group_totals((4, 8), (3, 8)));
    assert!(!archive_group_totals((3, 9), (3, 8)));
}
