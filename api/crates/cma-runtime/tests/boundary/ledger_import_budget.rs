use cma_runtime::ledger_import_budget::{
    Charge, EntryRefusal, ImportLimits, charge_import_entry, charge_import_metadata,
    charge_import_read, default_import_limits, import_within_deadline, remaining_import_limits,
};

#[test]
fn entry_charges_both_counters_before_first_refusal() {
    let exact = charge_import_entry(2, 8, 3, 3, 526);
    assert_eq!((exact.entries, exact.metadata), (3, 526));
    assert!(exact.refusal.is_none());

    let both = charge_import_entry(2, 8, 3, 2, 525);
    assert_eq!((both.entries, both.metadata), (3, 526));
    assert!(matches!(both.refusal, Some(EntryRefusal::Entries)));
    let metadata = charge_import_entry(2, 8, 3, 3, 525);
    assert_eq!((metadata.entries, metadata.metadata), (3, 526));
    assert!(matches!(metadata.refusal, Some(EntryRefusal::Metadata)));

    let full = charge_import_entry(usize::MAX, 8, 3, 0, 0);
    assert_eq!((full.entries, full.metadata), (usize::MAX, 8));
    assert!(matches!(full.refusal, Some(EntryRefusal::Overflow)));
    let full = charge_import_entry(2, usize::MAX, 3, 2, 0);
    assert_eq!((full.entries, full.metadata), (3, usize::MAX));
    assert!(matches!(full.refusal, Some(EntryRefusal::Overflow)));
}

#[test]
fn metadata_has_an_inclusive_limit_and_retains_its_total() {
    assert!(matches!(
        charge_import_metadata(8, 3, 526),
        Charge::Within(526)
    ));
    assert!(matches!(
        charge_import_metadata(8, 3, 525),
        Charge::Exceeds(526)
    ));
    assert!(matches!(
        charge_import_metadata(usize::MAX, 0, usize::MAX),
        Charge::Overflow
    ));
    assert!(matches!(
        charge_import_metadata(0, usize::MAX, usize::MAX),
        Charge::Overflow
    ));
    assert!(matches!(
        charge_import_metadata(0, usize::MAX / 2, usize::MAX),
        Charge::Overflow
    ));
}

#[test]
fn read_retains_the_requested_total_at_a_limit_refusal() {
    assert!(matches!(charge_import_read(8, 3, 11), Charge::Within(11)));
    assert!(matches!(charge_import_read(8, 3, 10), Charge::Exceeds(11)));
    assert!(matches!(
        charge_import_read(u64::MAX, 0, u64::MAX),
        Charge::Within(u64::MAX)
    ));
    assert!(matches!(
        charge_import_read(u64::MAX, 1, u64::MAX),
        Charge::Overflow
    ));
}

#[test]
fn deadline_accepts_equality() {
    assert!(import_within_deadline(16, 17));
    assert!(import_within_deadline(17, 17));
    assert!(!import_within_deadline(18, 17));
    assert!(import_within_deadline(u128::MAX, u128::MAX));
}

#[test]
fn default_limits_keep_the_original_capacity_and_deadline() {
    let limits = default_import_limits();
    assert_eq!(limits.entries, 65_536);
    assert_eq!(limits.bytes, 2_147_483_648);
    assert_eq!(limits.metadata_bytes, 25_165_824);
    assert_eq!(limits.deadline, (300, 0));
}

#[test]
fn remaining_limits_keep_capacities_and_saturate_elapsed_time() {
    for (deadline, elapsed, expected) in [
        ((2, 1), (1, 2), (0, 999_999_999)),
        ((2, 1), (2, 1), (0, 0)),
        ((2, 1), (2, 2), (0, 0)),
        ((u64::MAX, 999_999_999), (0, 0), (u64::MAX, 999_999_999)),
    ] {
        let limits = ImportLimits {
            entries: 3,
            bytes: 7,
            metadata_bytes: 11,
            deadline,
        };
        let remaining = remaining_import_limits(limits, elapsed);
        assert_eq!(remaining.deadline, expected);
        assert_eq!(
            (remaining.entries, remaining.bytes, remaining.metadata_bytes),
            (3, 7, 11)
        );
    }
}
