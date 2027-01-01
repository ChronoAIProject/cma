use cma_sandbox_adapter::home_export_transfer_policy::*;

#[test]
fn exporter_probe_and_receipt_keep_the_boundary() {
    assert_eq!(export_read_limit(0), Some(1));
    assert_eq!(export_read_limit(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(export_read_limit(u64::MAX), None);
    assert!(export_receipt_fits(256 * 1024, 256 * 1024));
    assert!(!export_receipt_fits(256 * 1024 + 1, 256 * 1024));
}

#[test]
fn exporter_archive_counts_actual_chunks() {
    assert!(export_archive_eof(0));
    assert!(!export_archive_eof(1));
    assert_eq!(export_archive_advance(3, 2, 5), Some(5));
    assert_eq!(export_archive_advance(3, 3, 5), None);
    assert_eq!(export_archive_advance(u64::MAX, 1, u64::MAX), None);
    assert!(export_archive_size_matches(5, 5));
    assert!(!export_archive_size_matches(4, 5));
    assert!(export_archive_digest_matches("01", "01"));
    assert!(!export_archive_digest_matches("1", "01"));
}

#[test]
fn exporter_exec_accepts_only_the_success_status() {
    assert!(export_exec_succeeded(Some("Success")));
    assert!(!export_exec_succeeded(Some("Failure")));
    assert!(!export_exec_succeeded(Some("success")));
    assert!(!export_exec_succeeded(None));
}

#[test]
fn exporter_storage_acknowledges_exact_archive() {
    let expected = ExportArchiveIdentity {
        object_reference: "home",
        sha256: "digest",
        size_bytes: 4,
    };
    assert!(export_archive_identity_matches(expected, expected));
    for changed in [
        ExportArchiveIdentity {
            object_reference: "another-home",
            ..expected
        },
        ExportArchiveIdentity {
            sha256: "another-digest",
            ..expected
        },
        ExportArchiveIdentity {
            size_bytes: 3,
            ..expected
        },
    ] {
        assert!(!export_archive_identity_matches(expected, changed));
    }
}

#[test]
fn exporter_archive_requires_a_bound_ready_source() {
    assert_eq!(export_lifecycle_tag(ExportLifecycle::Pending), 0);
    assert_eq!(export_lifecycle_tag(ExportLifecycle::Exporting), 1);
    assert_eq!(export_lifecycle_tag(ExportLifecycle::Ready), 2);
    assert_eq!(export_lifecycle_tag(ExportLifecycle::Failed), 3);
    assert!(export_archive_source_ready(2, Some("volume")));
    assert!(!export_archive_source_ready(2, None));
    assert!(!export_archive_source_ready(1, Some("volume")));
}
