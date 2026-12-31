use cma_runtime::ledger_format_io_rules::{
    format_file_metadata, format_payload_size, format_read_probe, lock_operation, writer_lock_size,
    MetadataHold,
};

#[test]
fn metadata_reports_the_original_first_failed_predicate() {
    use MetadataHold::{EffectiveOwner, PrivateMode, RegularFile, SingleLink, Size};
    assert!(matches!(
        format_file_metadata(false, 2, 0o777, 2, 3, 8193),
        Some(RegularFile)
    ));
    assert!(matches!(
        format_file_metadata(true, 2, 0o777, 2, 3, 8193),
        Some(SingleLink)
    ));
    assert!(matches!(
        format_file_metadata(true, 1, 0o640, 2, 3, 8193),
        Some(PrivateMode)
    ));
    assert!(matches!(
        format_file_metadata(true, 1, 0o600, 2, 3, 8193),
        Some(EffectiveOwner)
    ));
    assert!(matches!(
        format_file_metadata(true, 1, 0o600, 3, 3, 8193),
        Some(Size)
    ));
    assert!(format_file_metadata(true, 1, 0o600, 3, 3, 8192).is_none());
}

#[test]
fn format_metadata_byte_limit_is_inclusive() {
    assert!(format_payload_size(8191));
    assert!(format_payload_size(8192));
    assert!(!format_payload_size(8193));
}

#[test]
fn format_reader_samples_the_first_overflow_byte() {
    assert_eq!(format_read_probe(), 8193);
}

#[test]
fn writer_lock_requires_an_empty_file() {
    assert!(writer_lock_size(0));
    assert!(!writer_lock_size(1));
    assert!(!writer_lock_size(u64::MAX));
}

#[test]
fn lock_mode_and_diagnostic_name_move_together() {
    assert_eq!(lock_operation(false), ("lock_existing", false));
    assert_eq!(lock_operation(true), ("exclusive_lock", true));
}
