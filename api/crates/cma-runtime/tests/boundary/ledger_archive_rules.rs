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
